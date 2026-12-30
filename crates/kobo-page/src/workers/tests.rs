//! Pages that start workers.

use crate::live::Status;
use crate::net::{Arrival, Head, Net, Request};
use crate::{LivePage, Options};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

/// Answers with these files, by the last part of their address, and writes down
/// what it was asked for. Nobody can wait for an answer here, as on a reader.
struct Files {
    all: Vec<(&'static str, &'static str)>,
    asked: Rc<RefCell<Vec<String>>>,
    ready: VecDeque<(u64, Arrival)>,
}
impl Net for Files {
    fn start(&mut self, id: u64, request: Request) {
        let name = request.url.rsplit('/').next().unwrap_or("").to_string();
        self.asked.borrow_mut().push(name.clone());
        let file = self.all.iter().find(|f| f.0 == name);
        let kind = match name.ends_with(".txt") {
            true => "text/plain",
            false => "text/javascript",
        };
        let head = Head {
            status: if file.is_some() { 200 } else { 404 },
            url: request.url.clone(),
            headers: vec![("content-type".into(), kind.into())],
            ..Head::default()
        };
        let body = file.map_or("", |f| f.1);
        self.ready.push_back((id, Arrival::Head(head)));
        let body = Arrival::Data(body.as_bytes().to_vec());
        self.ready.push_back((id, body));
        self.ready.push_back((id, Arrival::Done));
    }
    fn cancel(&mut self, id: u64) {
        self.ready.retain(|a| a.0 != id);
    }
    fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
        self.ready.pop_front()
    }
    fn busy(&self) -> bool {
        !self.ready.is_empty()
    }
}

type Asked = Rc<RefCell<Vec<String>>>;
fn start(
    options: Options,
    script: &str,
    files: &[(&'static str, &'static str)],
) -> (LivePage, Asked) {
    let asked = Asked::default();
    let net = Files {
        all: files.to_vec(),
        asked: asked.clone(),
        ready: VecDeque::new(),
    };
    let mut p = LivePage::new("https://example.com/", options, Box::new(net));
    p.read(&format!("<!DOCTYPE html><script>{script}</script>"));
    p.end();
    rest(&mut p);
    (p, asked)
}
fn rest(p: &mut LivePage) {
    for _ in 0..20_000 {
        match p.step(Duration::ZERO) {
            Status::Until(t) => p.page().tasks.skip_to(t),
            Status::Idle | Status::Stopped => return,
            Status::Busy | Status::Waiting => {}
        }
    }
    panic!("it never rests: {:?}", p.page().console);
}
fn said(p: &mut LivePage) -> Vec<String> {
    p.page().console.clone()
}
/// What a page writes to the console that has a worker with this script.
fn talk(script: &str, worker: &'static str) -> Vec<String> {
    run(script, &[("w.js", worker)])
}
fn run(script: &str, files: &[(&'static str, &'static str)]) -> Vec<String> {
    said(&mut start(Options::default(), script, files).0)
}
/// Starts the worker `w.js` and writes down what it says.
const LISTEN: &str = "
    var w = new Worker('w.js', { name: 'helper' });
    w.onmessage = e => console.log(typeof e.data === 'string' ? e.data : JSON.stringify(e.data));
    w.onerror = e => { console.log('error: ' + e.message); e.preventDefault() };
";

#[test]
fn messages_go_both_ways_in_order() {
    let page = format!("{LISTEN} w.postMessage({{ a: [1, new Date(0)] }}); w.postMessage(2)");
    let worker = "
        postMessage('ready');
        onmessage = e => {
            const d = e.data;
            postMessage(d.a ? { a: d.a[0], date: d.a[1] instanceof Date } : d + 1);
        };";
    assert_eq!(
        talk(&page, worker),
        ["ready", r#"{"a":1,"date":true}"#, "3"]
    );
}
#[test]
fn a_buffer_is_handed_over_and_not_copied() {
    let page = format!(
        "{LISTEN} var b = new Uint8Array([1, 2, 3]).buffer;
        w.postMessage(b, [b]); console.log('here ' + b.byteLength)"
    );
    let worker = "onmessage = e => {
        const b = e.data; new Uint8Array(b)[0] = 9;
        postMessage([...new Uint8Array(b)].join());
        postMessage(b, { transfer: [b] });
        postMessage('there ' + b.byteLength);
    }";
    assert_eq!(talk(&page, worker), ["here 0", "9,2,3", "{}", "there 0"]);
}
/// Libraries that draw look for the name before they ask for a context.
#[cfg(feature = "gl")]
#[test]
fn a_worker_finds_the_names_of_what_draws_with_a_graphics_processor() {
    let worker = "postMessage([typeof WebGL2RenderingContext, typeof WebGLRenderingContext,
        typeof WebGLShader, WebGL2RenderingContext.TEXTURE_2D].join())";
    let said = talk(LISTEN, worker);
    assert_eq!(
        said.last().map(String::as_str),
        Some("function,function,function,3553")
    );
}
#[test]
fn a_worker_finds_what_belongs_to_it_and_no_document() {
    let worker = "postMessage([
        typeof window, typeof document, typeof Element, typeof localStorage, typeof SharedWorker,
        self instanceof DedicatedWorkerGlobalScope, self instanceof WorkerGlobalScope,
        self instanceof EventTarget, Object.prototype.toString.call(self), self === globalThis,
        name, location.href, location.pathname, String(location), navigator instanceof WorkerNavigator,
        navigator.userAgent.length > 5, navigator.language, navigator.serviceWorker === undefined,
        isSecureContext, crossOriginIsolated, origin, typeof crypto.randomUUID(), atob('aGk='),
        new URL('x', location).href, new TextEncoder().encode('ab').length,
        structuredClone({ a: 1 }).a, performance.now() > 0, typeof ReadableStream, typeof fetch,
        new FileReaderSync().readAsText(new Blob(['ho'])), typeof postMessage.call(undefined, 1),
    ].join(' '))";
    let said = talk(LISTEN, worker);
    assert_eq!(said.len(), 2, "{said:?}");
    let none = !cfg!(feature = "offline");
    let want = format!(
        "undefined undefined undefined undefined undefined true true true \
         [object DedicatedWorkerGlobalScope] true helper https://example.com/w.js /w.js \
         https://example.com/w.js true true en-US {none} true false https://example.com string hi \
         https://example.com/x 2 1 true function function ho undefined"
    );
    assert_eq!(said[1], want);
}
#[test]
fn a_page_with_workers_says_whether_it_has_service_workers_and_shares_no_memory() {
    let page = "
        console.log('serviceWorker' in navigator, crossOriginIsolated, typeof Worker, typeof SharedWorker);
        console.log(typeof SharedArrayBuffer, 'SharedArrayBuffer' in window);
        var w = new Worker('w.js'); w.onmessage = e => console.log(e.data)";
    let worker = "postMessage(typeof SharedArrayBuffer)";
    assert_eq!(
        run(page, &[("w.js", worker)]),
        [
            &*format!("{} false function function", cfg!(feature = "offline")),
            "undefined false",
            "undefined"
        ]
    );
}

// ---- importScripts ----

#[test]
fn files_that_a_script_names_run_where_it_asks_for_them() {
    let worker = "
        var log = ['begin'];
        Promise.resolve().then(() => log.push('later'));
        importScripts('a.js', './b.js');
        log.push('between');
        importScripts(`c.js`);
        log.push(typeof fromA, typeof c);
        setTimeout(() => postMessage(log.join(' ')));";
    let files = [
        ("w.js", worker),
        (
            "a.js",
            "var fromA = 1; log.push('a'); importScripts('d.js'); log.push('a2')",
        ),
        (
            "b.js",
            "log.push('b'); Promise.resolve().then(() => log.push('b later'))",
        ),
        ("c.js", "let c = 1; log.push('c')"),
        ("d.js", "log.push('d')"),
    ];
    assert_eq!(
        run(LISTEN, &files),
        ["begin a d a2 b between c number number later b later"]
    );
}
#[test]
fn a_script_waits_for_files_whose_names_it_makes_up() {
    let worker = "
        var log = [];
        const name = n => n + '.js';
        Promise.resolve().then(() => log.push('later'));
        function load(n) { try { importScripts(name(n)); return 'got' } catch (e) { return e.name + ' ' + e.message } }
        log.push(load('a'), load('none'), load('bad'), load('throws'));
        postMessage(log.join(', '));
        postMessage(typeof fromA);";
    let files = [
        ("w.js", worker),
        ("a.js", "var fromA = 1; log.push('in a')"),
        ("bad.js", "var = 1"),
        ("throws.js", "throw new RangeError('thrown')"),
    ];
    let mut said = run(LISTEN, &files);
    // The page's own console says which one it was.
    assert_eq!(
        said.remove(0),
        "The script at https://example.com/none.js could not be loaded."
    );
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(
        said[0].starts_with(
            "in a, got, NetworkError A script for the worker could not be loaded., SyntaxError"
        ),
        "{said:?}"
    );
    assert!(said[0].ends_with("RangeError thrown"), "{said:?}");
    assert_eq!(said[1], "number");
}
#[test]
fn a_run_that_begins_again_leaves_no_trace_of_the_first_one() {
    // The native `forEach` between the two cannot be put aside.
    let worker = "
        postMessage('hello');
        console.log('noted');
        setTimeout(() => postMessage('timer'));
        fetch('once.txt').then(r => r.text()).then(postMessage);
        new BroadcastChannel('all').postMessage('to all');
        ['a', 'b'].forEach(n => importScripts(n + '.js'));
        postMessage(a + b);";
    let files = [
        ("w.js", worker),
        ("a.js", "var a = 'A'"),
        ("b.js", "var b = 'B'"),
        ("once.txt", "text"),
    ];
    let page = format!(
        "new BroadcastChannel('all').onmessage = e => console.log(e.data);
         {LISTEN}"
    );
    let (mut p, asked) = start(Options::default(), &page, &files);
    let mut all = said(&mut p);
    all.sort();
    assert_eq!(all, ["AB", "hello", "noted", "text", "timer", "to all"]);
    let mut asked = asked.borrow().clone();
    asked.sort();
    assert_eq!(asked, ["a.js", "b.js", "once.txt", "w.js"]);
}
#[test]
fn files_can_be_asked_for_at_any_later_time() {
    let worker = "onmessage = e => { importScripts(e.data + '.js'); postMessage(value) }";
    let page = format!("{LISTEN} w.postMessage('a'); w.postMessage('b')");
    let files = [
        ("w.js", worker),
        ("a.js", "var value = 'A'"),
        ("b.js", "var value = 'B'"),
    ];
    assert_eq!(run(&page, &files), ["A", "B"]);
}
#[test]
fn a_request_that_a_worker_waits_for_holds_up_nobody_else() {
    let worker = "
        function get(url) {
            const x = new XMLHttpRequest(), log = [];
            x.onload = () => log.push('load');
            Promise.resolve().then(() => log.push('too early'));
            x.open('GET', url, false);
            x.send();
            return [x.status, x.responseText, ...log].join(' ');
        }
        postMessage(get('a.txt'));
        postMessage(['b.txt', 'c.txt'].map(get).join('; '));
        const x = new XMLHttpRequest();
        x.open('GET', 'a.txt', false);
        x.responseType = 'arraybuffer';
        x.send();
        postMessage(x.response.byteLength);";
    let files = [
        ("w.js", worker),
        ("a.txt", "one"),
        ("b.txt", "two"),
        ("c.txt", "three"),
    ];
    let (mut p, asked) = start(Options::default(), LISTEN, &files);
    assert_eq!(
        said(&mut p),
        ["200 one load", "200 two load; 200 three load", "3"]
    );
    let of_b = asked.borrow().iter().filter(|a| *a == "b.txt").count();
    assert_eq!(of_b, 1);
}

// ---- Errors ----

#[test]
fn an_error_in_a_worker_is_heard_of_by_its_owner() {
    let page = "
        var w = new Worker('w.js');
        w.onerror = e => console.log(e.message, e.filename, e.lineno, e instanceof ErrorEvent, e.error);";
    let said = talk(page, "\nthrow new Error('oh')");
    assert_eq!(
        said[0],
        "Uncaught Error: oh https://example.com/w.js 2 true null"
    );
    assert!(said[1].starts_with("Uncaught Error: oh"), "{said:?}");
    let inside = "onerror = (m) => { postMessage('inside: ' + m); return true }; undefined.x";
    let said = talk(LISTEN, inside);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with("inside: Uncaught TypeError"));
}
#[test]
fn all_who_listen_for_an_error_of_a_worker_hear_of_it_before_any_microtask_runs() {
    let inside = "
        var log = [];
        for (const name of ['one', 'two']) addEventListener('error', e => {
            log.push(name);
            Promise.resolve().then(() => log.push('after ' + name));
            e.preventDefault();
        });
        setTimeout(() => postMessage(log.join()));
        queueMicrotask(() => log.push('first'));
        throw 1;";
    assert_eq!(talk(LISTEN, inside), ["one,two,first,after one,after two"]);
}
#[test]
fn a_worker_gets_no_style_sheets_as_modules() {
    let inside = "import('./a.css', { with: { type: 'css' } })
        .catch(e => postMessage(e.name));";
    assert_eq!(talk(LISTEN, inside), ["TypeError"]);
}
#[test]
fn a_worker_without_a_script_gives_a_plain_error_event() {
    let page = "
        var w = new Worker('none.js');
        w.onerror = e => console.log(e.type, e instanceof ErrorEvent);
        new Worker('https://other.example/w.js').onerror = e => console.log('other', e.type);
        try { new Worker('http://[') } catch (e) { console.log(e.name) }
        try { new Worker('w.js', { type: 'odd' }) } catch (e) { console.log(e.name) }
        try { Worker('w.js') } catch (e) { console.log(e.name) }";
    let said = run(page, &[]);
    assert_eq!(said[..3], ["SyntaxError", "TypeError", "TypeError"]);
    for line in ["error false", "other error"] {
        assert!(said.contains(&line.to_string()), "{said:?}");
    }
}
fn hasty() -> Options {
    Options {
        patience: Duration::from_millis(300),
        ..Options::default()
    }
}
#[test]
fn a_worker_that_never_ends_is_ended_and_the_page_goes_on() {
    let page = format!(
        "{LISTEN} var n = 0; var t = setInterval(() => {{ if (++n == 5) {{ console.log('five'); clearInterval(t) }} }}, 1)"
    );
    for worker in [
        "for (;;);",
        "[1].forEach(() => { for (;;); }); ",
        "onmessage = () => { for (;;); }; new BroadcastChannel('x').onmessage = () => {}; for (;;);",
    ] {
        let (mut p, _) = start(hasty(), &page, &[("w.js", worker)]);
        let all = said(&mut p);
        assert!(all.contains(&"five".into()), "{worker}: {all:?}");
        assert_eq!(p.eval("1 + 1").as_deref(), Ok("2"), "{worker}");
        let ended = all.iter().any(|l| l.contains("too long") || l.contains("ran for more than"));
        assert!(ended, "{worker}: {all:?}");
    }
    // The body of a module is put aside in the same way.
    let page = page.replace("name: 'helper'", "type: 'module'");
    let files = [
        ("w.js", "import './a.js'; postMessage('b'); for (;;);"),
        ("a.js", "postMessage('a')"),
    ];
    let (mut p, _) = start(hasty(), &page, &files);
    let all = said(&mut p);
    for what in ["a", "b", "five"] {
        assert!(all.contains(&what.into()), "{what}: {all:?}");
    }
    let ended = all
        .iter()
        .any(|l| l.contains("too long") || l.contains("ran for more than"));
    assert!(ended, "{all:?}");
}
#[test]
fn a_worker_that_is_a_module_gets_what_it_imports_when_it_is_the_only_one() {
    let page = LISTEN.replace("name: 'helper'", "type: 'module'");
    let files = [
        ("w.js", "import { x } from './a.js'; postMessage(x)"),
        ("a.js", "export const x = 'x'"),
    ];
    assert_eq!(run(&page, &files), ["x"]);
}
#[test]
fn a_long_script_of_a_worker_takes_turns_with_the_page() {
    let page = "
        var ticks = 0, began = false;
        var w = new Worker('w.js');
        var t = setInterval(() => { if (began) ticks++ }, 1);
        w.onmessage = e => {
            if (e.data == 'begin') { began = true; return }
            clearInterval(t); console.log(e.data, ticks > 1);
        }";
    let worker = "
        onmessage = () => {};
        setTimeout(() => {
            postMessage('begin');
            let s = 0;
            const end = Date.now() + 700;
            for (let i = 0; Date.now() < end; i++) s = (s + i) % 7;
            postMessage(typeof s);
        });";
    let options = Options {
        patience: Duration::from_secs(5),
        ..Options::default()
    };
    // Here the clock is not to be moved on, as the page has to live through it.
    let (mut p, _) = start(options, page, &[("w.js", worker)]);
    p.run(Duration::from_secs(5));
    assert_eq!(said(&mut p), ["number true"]);
}

// ---- Memory ----

fn small() -> Options {
    Options {
        heap: 12 << 20,
        patience: Duration::from_secs(20),
        ..Options::default()
    }
}
const FILL: &str = "var l = []; for (;;) l.push({ a: [1, 2, 3], b: 'x' + l.length })";

#[test]
fn a_worker_that_fills_the_heap_ends_with_an_error_and_the_page_goes_on() {
    let page = format!("{LISTEN} setTimeout(() => console.log('still here'), 50)");
    let (mut p, _) = start(small(), &page, &[("w.js", FILL)]);
    // Which of the two comes first depends on how fast the heap fills.
    let mut all = said(&mut p);
    all.sort_unstable();
    assert_eq!(
        all,
        [
            "error: The worker was stopped: it needs too much memory",
            "still here"
        ]
    );
    assert_eq!(p.eval("w.postMessage(1); 'fine'").as_deref(), Ok("fine"));
    let room = "var m = []; for (let i = 0; i < 50000; i++) m.push({ i }); m.length";
    assert_eq!(p.eval(room).as_deref(), Ok("50000"));
}
#[test]
fn a_page_that_needs_the_memory_gets_that_of_its_workers() {
    // It keeps less than its share, and the page more and more.
    let half = "var l = []; for (let i = 0; i < 8000; i++) l.push({ a: [i], b: 'x' + i }); postMessage('full')";
    let (mut p, _) = start(small(), LISTEN, &[("w.js", half)]);
    assert_eq!(said(&mut p), ["full"]);
    let more =
        "var l = globalThis.l || []; for (let i = 0; i < 2000; i++) l.push({ a: [i], b: 'x' + i })";
    for _ in 0..100 {
        assert!(p.eval(more).is_ok(), "the page itself has to go on");
        rest(&mut p);
        if said(&mut p).len() > 1 {
            break;
        }
    }
    assert_eq!(
        said(&mut p)[1..],
        ["error: The worker was stopped: the page needs the memory"]
    );
}
#[test]
fn a_page_that_fills_the_heap_ends_as_it_does_without_workers() {
    let (mut p, _) = start(small(), LISTEN, &[("w.js", "onmessage = () => {}")]);
    assert!(p.eval(FILL).is_err());
    assert_eq!(p.step(Duration::ZERO), Status::Stopped);
}

#[test]
fn a_worker_keeps_a_quarter_at_most_and_may_make_far_more() {
    let options = || Options {
        heap: 32 << 20,
        ..small()
    };
    let worker =
        "var l = []; for (let i = 0; i < 1e6; i++) l = [l.length, { a: [i] }]; postMessage('done')";
    let (mut p, _) = start(options(), LISTEN, &[("w.js", worker)]);
    assert_eq!(said(&mut p), ["done"]);
    // It takes its time, so that no turn makes much.
    let worker = "var l = [];
        onmessage = () => { for (let i = 0; i < 2000; i++) l.push({ a: [i], b: 'x' + i }); postMessage(l.length) }";
    let page = "
        var w = new Worker('w.js'), last = 0;
        w.onmessage = e => { last = e.data; if (last < 1e5) w.postMessage(0) };
        w.onerror = e => { console.log(e.message, last > 1e4, last < 1e5); e.preventDefault() };
        w.postMessage(0)";
    let (mut p, _) = start(options(), page, &[("w.js", worker)]);
    assert_eq!(
        said(&mut p),
        ["The worker was stopped: it needs too much memory true true"]
    );
    let room = "var m = []; for (let i = 0; i < 90000; i++) m.push({ i }); m.length";
    assert_eq!(p.eval(room).as_deref(), Ok("90000"));
}
#[test]
fn workers_begin_when_the_first_screen_is_there() {
    let asked = Asked::default();
    let net = Files {
        all: vec![("w.js", "postMessage('begun')")],
        asked: asked.clone(),
        ready: VecDeque::new(),
    };
    let options = Options {
        early: true,
        fonts: Some(Rc::new(kobo_flow::Average)),
        ..Options::default()
    };
    let mut p = LivePage::new("https://example.com/", options, Box::new(net));
    p.read(&format!("<!DOCTYPE html><p>One<script>{LISTEN}</script>"));
    for _ in 0..200 {
        p.step(Duration::ZERO);
    }
    assert_eq!(*asked.borrow(), ["w.js"]);
    assert!(said(&mut p).is_empty());
    p.read("<p>Two");
    p.end();
    for _ in 0..200 {
        p.step(Duration::ZERO);
        p.first_screen();
    }
    assert_eq!(said(&mut p), ["begun"]);
}

// ---- How many, and how they end ----

#[test]
fn there_are_two_dozen_at_most() {
    let page = "
        var all = [];
        for (let i = 0; i < 26; i++) {
            const w = new Worker('w.js');
            all.push(w);
            w.onmessage = () => console.log('worker ' + i);
            w.onerror = () => console.log('none ' + i);
        }
        setTimeout(() => {
            all[0].terminate();
            const w = new Worker('w.js');
            all.push(w);
            w.onmessage = () => console.log('another');
        }, 500)";
    let mut said = talk(page, "postMessage(1); onmessage = () => {}");
    said.retain(|l| !l.starts_with("The worker"));
    said.sort();
    let mut wanted: Vec<String> = (0..24).map(|i| format!("worker {i}")).collect();
    wanted.extend(["another", "none 24", "none 25"].map(String::from));
    wanted.sort();
    assert_eq!(said, wanted);
}
#[test]
fn a_worker_that_is_ended_says_nothing_any_more() {
    let page = format!("{LISTEN} w.postMessage(1); setTimeout(() => w.terminate(), 100)");
    let worker = "let n = 0; onmessage = () => setInterval(() => postMessage(++n), 40)";
    let said = talk(&page, worker);
    assert!(said.len() < 4, "{said:?}");
    let worker = "
        close();
        postMessage('last words');
        setTimeout(() => postMessage('never'));
        onmessage = () => postMessage('never')";
    let page = format!("{LISTEN} w.postMessage(1); setTimeout(() => w.postMessage(2), 50)");
    assert_eq!(talk(&page, worker), ["last words"]);
}
#[test]
fn a_worker_that_nobody_can_reach_goes_with_the_garbage() {
    let page = "(() => { new Worker('w.js'); new Worker('busy.js') })()";
    let files = [
        ("w.js", "onmessage = () => {}"),
        (
            "busy.js",
            "new BroadcastChannel('x').onmessage = () => { throw 1 }",
        ),
    ];
    let (mut p, _) = start(Options::default(), page, &files);
    p.vm.collect_garbage();
    rest(&mut p);
    p.vm.collect_garbage();
    let left = super::workers(p.page()).all.len();
    assert_eq!(left, 1);
}
#[test]
fn the_functions_of_a_worker_are_written_down_once() {
    let page =
        "var w = new Worker('w.js'); w.onmessage = () => { w.terminate(); console.log('done') }";
    let worker = "new URL('x:y'); new Blob([]); crypto.subtle; postMessage(1)";
    let (mut p, _) = start(Options::default(), page, &[("w.js", worker)]);
    let first = p.vm.count_natives();
    for _ in 0..3 {
        assert!(p.eval(page).is_ok());
        rest(&mut p);
    }
    let now = p.vm.count_natives();
    assert!(now < first + 40, "{first} {now}");
}

// ---- Other kinds ----

#[test]
fn modules_and_scripts_in_the_page_itself_work_too() {
    let page = "
        const hear = (w, name) => { w.onmessage = e => console.log(name, e.data) };
        hear(new Worker('m.js', { type: 'module' }), 'module');
        const url = URL.createObjectURL(new Blob(['importScripts(\"https://example.com/lib.js\"); postMessage([lib, origin, location.protocol].join())']));
        hear(new Worker(url), 'blob');
        URL.revokeObjectURL(url);
        hear(new Worker('data:text/javascript,postMessage(origin + isSecureContext)'), 'data');";
    let module = "
        import { x } from './lib2.js';
        let e; try { importScripts('a.js') } catch (t) { e = t.name }
        const later = await import('./lib3.js');
        onmessage = () => {};
        postMessage([x, e, later.default, import.meta.url, this === undefined].join())";
    let files = [
        ("m.js", module),
        ("lib.js", "var lib = 'lib'"),
        ("lib2.js", "export const x = 'x'"),
        ("lib3.js", "export default 'later'"),
    ];
    let mut said = run(page, &files);
    said.sort();
    assert_eq!(
        said,
        [
            "blob lib,https://example.com,blob:",
            "data nulltrue",
            "module x,TypeError,later,https://example.com/m.js,true"
        ]
    );
}
#[test]
fn a_worker_can_have_workers() {
    let worker = "
        const w = new Worker('inner.js');
        w.onmessage = e => postMessage('outer ' + e.data);
        w.onerror = e => { postMessage(e.message); };
        w.postMessage('x')";
    let inner = "onmessage = e => { postMessage('inner ' + e.data); throw 'up' }";
    let said = run(LISTEN, &[("w.js", worker), ("inner.js", inner)]);
    assert_eq!(said, ["outer inner x", "Uncaught up", "error: Uncaught up"]);
}
#[test]
fn a_shared_worker_is_there_once_for_all_who_want_it() {
    let page = "
        const add = name => {
            const w = new SharedWorker('s.js', name);
            w.port.onmessage = e => console.log(name, e.data);
            w.port.postMessage('hi');
            return w;
        };
        var a = add('one'), b = add('one'), c = add('two');
        console.log(a.port instanceof MessagePort, a.port === a.port)";
    let worker = "
        let n = 0;
        onconnect = e => {
            const port = e.ports[0], own = ++n;
            port.onmessage = m => port.postMessage([m.data, own, name, e.source === port].join());
        };
        if (!(self instanceof SharedWorkerGlobalScope) || self.postMessage) throw 'wrong'";
    let mut said = run(page, &[("s.js", worker)]);
    said.sort();
    assert_eq!(
        said,
        [
            "one hi,1,one,true",
            "one hi,2,one,true",
            "true true",
            "two hi,1,two,true"
        ]
    );
}
#[test]
fn a_shared_worker_stays_for_as_long_as_one_window_has_it() {
    let page = "
        const doc = `<script>
            var w = new SharedWorker('/s.js');
            w.port.onmessage = e => parent.console.log('frame', e.data);
        </` + 'script>';
        const f = document.body.appendChild(document.createElement('iframe'));
        f.onload = () => setTimeout(() => {
            var w = new SharedWorker('/s.js');
            w.port.onmessage = e => {
                console.log('page', e.data);
                if (e.data == 2) { f.remove(); w.port.postMessage(0); }
            };
        }, 20);
        f.srcdoc = doc;";
    let worker = "
        let n = 0;
        onconnect = e => {
            const port = e.ports[0];
            port.onmessage = () => port.postMessage('still ' + n);
            port.postMessage(++n);
        };";
    let page = format!("addEventListener('load', () => {{ {page} }})");
    let said = run(&page, &[("s.js", worker)]);
    assert_eq!(said, ["frame 1", "page 2", "page still 2"]);
}
#[test]
fn ports_and_channels_lead_into_workers() {
    let page = "
        var one = new Worker('w.js'), two = new Worker('w.js');
        var c = new MessageChannel();
        one.postMessage('port', [c.port1]);
        two.postMessage('port', [c.port2]);
        var all = new BroadcastChannel('all');
        all.onmessage = e => console.log(e.data);
        setTimeout(() => one.postMessage('go'), 50)";
    let worker = "
        const all = new BroadcastChannel('all');
        let port;
        onmessage = e => {
            if (e.ports[0]) {
                port = e.ports[0];
                port.onmessage = e => all.postMessage('by port: ' + e.data);
            } else {
                port.postMessage('went ' + e.data);
            }
        };";
    assert_eq!(talk(page, worker), ["by port: went go"]);
}
#[test]
fn listeners_hear_of_an_event_in_order_although_the_first_one_takes_long() {
    let worker = "
        const spin = ms => { const end = Date.now() + ms; while (Date.now() < end); };
        const log = [];
        addEventListener('message', e => { spin(250); log.push(e.eventPhase, e.currentTarget === self, 'first'); Promise.resolve().then(() => log.push('job')) }, true);
        addEventListener('message', e => { spin(250); log.push('second') }, { once: true });
        onmessage = e => { log.push('last'); postMessage(log.join(' ')); };";
    let page = format!("{LISTEN} w.postMessage(1)");
    assert_eq!(talk(&page, worker), ["2 true first job second last"]);
}

#[test]
fn a_page_and_its_worker_wait_for_the_same_lock() {
    let page = "navigator.locks.request('a', l => new Promise(r => {
            const w = new Worker('w.js');
            w.onmessage = e => { console.log(e.data); if (e.data == 'asks') setTimeout(() => {
                console.log('gives'); r() }, 50) } }))";
    let worker =
        "postMessage('asks'); navigator.locks.request('a', l => postMessage('has ' + l.name))";
    let said = talk(page, worker);
    assert!(said.join("|").contains("asks|gives|has a"), "{said:?}");
}

#[test]
fn a_worker_may_ask_what_it_may_do() {
    let worker = "navigator.permissions.query({ name: 'geolocation' }).then(s => postMessage(
        s.state + ' ' + new URLPattern({ pathname: '/:a' }).exec('https://a.test/x').pathname.groups.a
        + ' ' + typeof navigator.storage.estimate))";
    let said = talk(LISTEN, worker);
    assert!(said.iter().any(|l| l.ends_with(" x function")), "{said:?}");
}
#[test]
fn a_page_that_always_asks_for_idle_moments_leaves_time_to_its_workers() {
    let said = talk(
        &format!(
            "{LISTEN} var n = 0, others = 0, from = performance.now();
             requestIdleCallback(function again(d) {{
                 if (++n < 5) return requestIdleCallback(again);
                 // Each came in a period of its own, which has fifty
                 // milliseconds when nothing else is to come.
                 console.log(others, performance.now() - from >= 150);
             }});
             requestIdleCallback(() => others++);
             cancelIdleCallback(requestIdleCallback(() => others++))"
        ),
        "postMessage('from the worker')",
    );
    assert_eq!(said, ["from the worker", "1 true"]);
}

#[test]
fn a_worker_is_told_how_what_it_waited_for_was_loaded() {
    let worker = "const x = new XMLHttpRequest();
        x.open('GET', 'a.txt', false);
        x.send();
        setTimeout(() => {
            const all = performance.getEntriesByType('resource');
            postMessage(all.map(e => e.initiatorType + ' ' + e.name.split('/').pop()).join());
        }, 5);";
    let page = format!(
        "{LISTEN} setTimeout(() => {{
            const all = performance.getEntriesByType('resource').map(e => e.name);
            console.log(all.filter(n => n.endsWith('a.txt')).length) }}, 50)"
    );
    let said = run(&page, &[("w.js", worker), ("a.txt", "text")]);
    // It is not for the page to hear of.
    assert_eq!(said, ["xmlhttprequest a.txt", "0"]);
}

#[test]
fn the_address_of_a_blob_ends_with_the_worker_that_has_made_it() {
    let page = "
        var w = new Worker('w.js');
        const load = url => fetch(url).then(r => r.text(), () => 'nothing there');
        w.onmessage = async e => {
            console.log(await load(e.data));
            w.terminate();
            console.log(await load(e.data));
        }";
    let worker = "postMessage(URL.createObjectURL(new Blob(['something'])))";
    assert_eq!(talk(page, worker), ["something", "nothing there"]);
}
#[test]
fn a_worker_counts_its_own_timers_from_one() {
    let page = format!("setTimeout(() => {{}}); setTimeout(() => {{}}); {LISTEN}");
    let worker = "
        const first = setTimeout(() => postMessage('never'));
        clearTimeout(first);
        const every = setInterval(() => {}, 1e6);
        clearInterval(every);
        postMessage([first, every].join())";
    assert_eq!(talk(&page, worker), ["1,2"]);
}
#[test]
fn a_worker_that_closes_is_not_heard_on_a_channel_any_more() {
    let page = "
        var c = new BroadcastChannel('all');
        c.onmessage = e => console.log(e.data);
        var w = new Worker('w.js')";
    let worker = "
        const c = new BroadcastChannel('all');
        c.postMessage('before');
        close();
        c.postMessage('after')";
    assert_eq!(talk(page, worker), ["before"]);
}
#[test]
fn a_port_that_is_closed_tells_nobody_of_it() {
    let page = "
        var c = new MessageChannel();
        c.port1.addEventListener('close', () => console.log('heard'));
        c.port1.start();
        c.port2.close();
        console.log('onclose' in c.port1)";
    assert_eq!(run(page, &[]), ["false"]);
}

#[test]
fn a_shared_worker_that_wants_to_outlives_the_window_that_has_it() {
    let page = "
        const connect = (of, options) => new Promise(done => {
            const w = new of.SharedWorker('/s.js', options);
            w.port.onmessage = e => done(e.data);
        });
        (async () => {
            for (const extendedLifetime of [true, false]) {
                const f = document.body.appendChild(document.createElement('iframe'));
                const options = { name: String(extendedLifetime), extendedLifetime };
                await connect(f.contentWindow, options);
                f.remove();
                await new Promise(done => setTimeout(done, 100));
                console.log(await connect(window, options));
            }
        })()";
    let worker = "let n = 0; onconnect = e => e.ports[0].postMessage(++n)";
    let page = format!("addEventListener('load', () => {{ {page} }})");
    assert_eq!(run(&page, &[("s.js", worker)]), ["2", "1"]);
}
