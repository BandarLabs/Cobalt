//! Pages whose scripts have memory in common.

use crate::live::Status;
use crate::net::Offline;
use crate::{LivePage, Options};
use std::time::{Duration, Instant};

/// What a page writes to the console whose server sends these headers.
fn run(headers: &[(&str, &str)], script: &str) -> Vec<String> {
    let headers = headers.iter().map(|h| (h.0.into(), h.1.into())).collect();
    let options = Options {
        headers,
        ..Options::default()
    };
    let mut p = LivePage::new("https://example.com/", options, Box::new(Offline::new()));
    p.read(&format!("<!DOCTYPE html><script>{script}</script>"));
    p.end();
    for _ in 0..20_000 {
        match p.step(Duration::ZERO) {
            // `Atomics` goes by the clock of the device, which nobody can move.
            Status::Until(t) => std::thread::sleep(t.saturating_duration_since(Instant::now())),
            Status::Idle | Status::Stopped => return p.page().console.clone(),
            Status::Busy | Status::Waiting => {}
        }
    }
    panic!("it never rests: {:?}", p.page().console);
}
const APART: &[(&str, &str)] = &[
    ("Cross-Origin-Opener-Policy", "same-origin"),
    ("Cross-Origin-Embedder-Policy", "require-corp"),
];
/// Starts a worker with a script of the page's own.
const WORKER: &str = "
    const worker = text => new Worker(URL.createObjectURL(new Blob([text])));
";

#[test]
fn only_a_page_that_asks_for_both_stands_apart() {
    let script = "console.log(crossOriginIsolated, typeof SharedArrayBuffer)";
    assert_eq!(run(APART, script), ["true function"]);
    assert_eq!(run(&APART[..1], script), ["false undefined"]);
    assert_eq!(run(&APART[1..], script), ["false undefined"]);
    let refuses = ("Permissions-Policy", "cross-origin-isolated=()");
    let refuses = [APART[0], APART[1], refuses];
    assert_eq!(run(&refuses, script), ["false undefined"]);
}
#[test]
fn a_worker_sees_what_the_page_writes_and_the_other_way_around() {
    let script = format!(
        "{WORKER}
        const a = new Int32Array(new SharedArrayBuffer(8));
        const w = worker(`onmessage = e => {{
            const b = e.data;
            b[1] = b[0] + 1;
            postMessage([crossOriginIsolated, b.buffer instanceof SharedArrayBuffer].join());
        }}`);
        a[0] = 41;
        w.onmessage = e => console.log(e.data, a[1], a.buffer.byteLength);
        w.postMessage(a);"
    );
    assert_eq!(run(APART, &script), ["true,true 42 8"]);
}
#[test]
fn a_buffer_that_grows_is_as_large_everywhere() {
    let script = "
        const a = new SharedArrayBuffer(4, { maxByteLength: 16 });
        const b = structuredClone(a);
        b.grow(12);
        console.log(a === b, a.byteLength, b.maxByteLength, new Uint8Array(a).length)";
    assert_eq!(run(APART, script), ["false 12 16 12"]);
}
#[test]
fn a_worker_waits_until_it_is_woken_or_its_time_is_over() {
    let script = format!(
        "{WORKER}
        const a = new Int32Array(new SharedArrayBuffer(8));
        const w = worker(`onmessage = e => {{
            postMessage('waits');
            postMessage(Atomics.wait(e.data, 0, 0));
            postMessage(Atomics.wait(e.data, 0, 0, 10));
            postMessage(Atomics.wait(e.data, 0, 1));
        }}`);
        w.onmessage = e => {{
            console.log(e.data);
            if (e.data === 'waits') setTimeout(() => console.log(Atomics.notify(a, 0)), 5);
        }};
        w.postMessage(a);
        try {{ Atomics.wait(a, 0, 0) }} catch (e) {{ console.log(e.name) }}"
    );
    let want = ["TypeError", "waits", "1", "ok", "timed-out", "not-equal"];
    assert_eq!(run(APART, &script), want);
}
#[test]
fn a_promise_is_kept_when_a_worker_wakes_the_page_or_time_is_over() {
    let script = format!(
        "{WORKER}
        const a = new Int32Array(new SharedArrayBuffer(8));
        Atomics.waitAsync(a, 1, 0, 5).value.then(how => {{
            console.log(how);
            const w = worker(`onmessage = e => Atomics.notify(e.data, 0)`);
            Atomics.waitAsync(a, 0, 0).value.then(how => console.log(how));
            w.postMessage(a);
        }});"
    );
    assert_eq!(run(APART, &script), ["timed-out", "ok"]);
}
#[test]
fn shared_memory_is_neither_kept_nor_given_to_whoever_wants_its_own() {
    let script = "
        const a = new SharedArrayBuffer(8);
        for (const run of [
            () => history.pushState(a, ''),
            () => crypto.getRandomValues(new Uint8Array(a)),
            () => structuredClone(a, { transfer: [a] }),
        ]) try { run(); console.log('fine') } catch (e) { console.log(e.name) }";
    let want = ["DataCloneError", "TypeError", "DataCloneError"];
    assert_eq!(run(APART, script), want);
}
