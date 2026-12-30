//! Tests of scripts that never end, and of what is left of the page after them.

use crate::live::Status;
use crate::net::{Arrival, Head, Net, Request};
use crate::{LivePage, Options};
use kobo_dom::Data;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

/// Answers every request for a script with one that says its address, and those
/// for a sheet with one that has no rules.
#[derive(Default)]
struct Scripts(VecDeque<(u64, Arrival)>);
impl Net for Scripts {
    fn start(&mut self, id: u64, request: Request) {
        let name = request.url.rsplit('/').next().unwrap_or("").to_string();
        let body = match name.starts_with("endless") {
            true => "for (;;);".to_string(),
            false => format!("console.log('{name}');"),
        };
        let kind = match name.ends_with(".css") {
            true => "text/css",
            false => "text/javascript",
        };
        let head = Head {
            status: 200,
            url: request.url.clone(),
            headers: vec![("content-type".into(), kind.into())],
            ..Head::default()
        };
        self.0.push_back((id, Arrival::Head(head)));
        self.0.push_back((id, Arrival::Data(body.into_bytes())));
        self.0.push_back((id, Arrival::Done));
    }
    fn cancel(&mut self, id: u64) {
        self.0.retain(|a| a.0 != id);
    }
    fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
        self.0.pop_front()
    }
    fn busy(&self) -> bool {
        !self.0.is_empty()
    }
}

fn hasty(patience: u64) -> Options {
    Options {
        patience: Duration::from_millis(patience),
        ..Options::default()
    }
}
/// What the scripts of a page wrote and how many of them were ended. On a busy
/// machine a harmless script may be ended too, so when it is not what is
/// `wanted`, all get more time.
fn asked<const N: usize>(html: &str, wanted: ([&str; N], usize)) -> LivePage {
    let mut p = page(hasty(40), html);
    for patience in [400, 4000] {
        if said(&mut p) == wanted.0 && wanted.1 == ended(&mut p) {
            break;
        }
        p = page(hasty(patience), html);
    }
    p
}
/// Reads a page and lets it run until nothing is left to do.
fn page(options: Options, html: &str) -> LivePage {
    let mut p = LivePage::new(
        "https://example.com/",
        options,
        Box::new(Scripts::default()),
    );
    p.read(html);
    p.end();
    rest(&mut p);
    p
}
fn rest(p: &mut LivePage) {
    for _ in 0..2000 {
        match p.step(Duration::ZERO) {
            Status::Until(t) => p.page().tasks.skip_to(t),
            Status::Idle | Status::Stopped => return,
            Status::Busy | Status::Waiting => {}
        }
    }
    panic!("it never rests: {:?}", p.page().console);
}
/// What scripts wrote, without what the page itself had to say.
fn said(p: &mut LivePage) -> Vec<String> {
    let all = p.page().console.iter();
    all.filter(|l| !l.starts_with("A script was ended") && !l.starts_with("The page's scripts"))
        .cloned()
        .collect()
}
fn ended(p: &mut LivePage) -> usize {
    let all = p.page().console.iter();
    all.filter(|l| l.starts_with("A script was ended")).count()
}

/// Ways not to come to an end, each with a script that says what it must not.
const ENDLESS: &[(&str, &str)] = &[
    ("a script", "for (;;);"),
    ("a timer", "setTimeout(() => { for (;;); });"),
    ("a timer that comes again", "const i = setInterval(() => { clearInterval(i); for (;;); });"),
    ("a listener", "document.body.onclick = () => { for (;;); }; document.body.click();"),
    ("a listener for the end of the document", "addEventListener('DOMContentLoaded', () => { for (;;); });"),
    ("a listener for load", "addEventListener('load', () => { for (;;); });"),
    ("a listener for readystatechange", "const f = () => { document.removeEventListener('readystatechange', f); for (;;); }; document.addEventListener('readystatechange', f);"),
    ("a promise job", "Promise.resolve().then(() => { for (;;); });"),
    ("promise jobs that make more", "(function f() { Promise.resolve().then(f); })();"),
    ("microtasks that make more", "(function f() { queueMicrotask(f); })();"),
    ("an async function", "(async () => { try { await 0; for (;;); } catch { console.log('caught'); } finally { console.log('finally'); } })();"),
    ("a mutation observer", "const o = new MutationObserver(() => { o.disconnect(); for (;;); }); o.observe(document.body, { childList: true }); document.body.append('x');"),
    ("a custom element's reaction", "customElements.define('x-a', class extends HTMLElement { connectedCallback() { for (;;); } }); document.body.append(document.createElement('x-a'));"),
    ("a custom element's constructor", "customElements.define('x-a', class extends HTMLElement { constructor() { super(); for (;;); } }); document.createElement('x-a');"),
    ("a comparison", "[3, 1, 2].sort(() => { for (;;); });"),
    ("a replacement", "'abc'.replace(/b/g, () => { for (;;); });"),
    ("a callback of map", "[1, 2].map(() => { for (;;); });"),
    ("a getter", "JSON.stringify({ get a() { for (;;); } });"),
    ("a reviver", "JSON.parse('[1, 2]', () => { for (;;); });"),
    ("a proxy's trap", "'a' in new Proxy({}, { has() { for (;;); } });"),
    ("a generator", "function* g() { try { for (;;); } finally { console.log('finally'); } } for (const x of g());"),
    ("an iterator that is closed", "const it = { [Symbol.iterator]() { return this; }, next() { return { value: 1 }; }, return() { console.log('closed'); return {}; } }; for (const x of it) for (;;);"),
    ("a frame", "requestAnimationFrame(() => { for (;;); });"),
    ("an idle moment", "requestIdleCallback(() => { for (;;); });"),
    ("one that catches everything", "try { for (;;); } catch { console.log('caught'); } finally { console.log('finally'); for (;;); }"),
    ("one that calls itself", "(function f() { try { f(); } finally { f(); } })();"),
    ("a pattern", "/^(a+)+$/.test('a'.repeat(60) + 'b');"),
];

#[test]
fn a_script_without_end_is_ended_and_the_page_goes_on() {
    for (what, script) in ENDLESS {
        let html = format!(
            "<!doctype html><body><script>
                addEventListener('DOMContentLoaded', () => console.log('read'));
                addEventListener('load', () => console.log('loaded'));
            </script><script>{{ {script} }}</script><p id=p>text</p>
            <script>console.log('next', p.textContent);</script>"
        );
        let wanted = ["next text", "read", "loaded"];
        let mut p = asked(&html, (wanted, 1));
        assert_eq!(said(&mut p), wanted, "{what}");
        assert_eq!(ended(&mut p), 1, "{what}: {:?}", p.page().console);
        assert!(p.loading().loaded, "{what}");
        assert_eq!(p.eval("p.id").as_deref(), Ok("p"), "{what}");
    }
}

#[test]
fn after_the_third_one_no_script_of_the_page_runs() {
    for three in ENDLESS.chunks(3) {
        let what: Vec<&str> = three.iter().map(|e| e.0).collect();
        let scripts = three.iter().enumerate().map(|(i, e)| {
            let script = e.1.replace("x-a", &format!("x-{i}"));
            format!("<script>{{ {script} }}</script>")
        });
        let html = format!(
            "<!doctype html><body>{}<script>setTimeout(() => console.log('late'), 9000);</script>",
            scripts.collect::<String>()
        );
        let mut p = asked(&html, ([""; 0], 3));
        assert_eq!(ended(&mut p), 3, "{what:?}: {:?}", p.page().console);
        assert_eq!(said(&mut p), [""; 0], "{what:?}");
        assert_eq!(p.step(Duration::ZERO), Status::Stopped, "{what:?}");
        assert!(p.eval("1").is_err(), "{what:?}");
    }
}

#[test]
fn modules_after_an_endless_one_run_and_whoever_imports_it_hears_of_it() {
    let html = "<!doctype html>
        <script type=module>import 'https://example.com/endless.js';</script>
        <script type=module>console.log('next');</script>
        <script type=module>
            import('https://example.com/endless.js').catch(e => console.log(e.name));
        </script>
        <script type=module>import 'https://example.com/fine.js'; console.log('last');</script>";
    let wanted = ["next", "RangeError", "fine.js", "last"];
    let mut p = asked(html, (wanted, 1));
    assert_eq!(said(&mut p), wanted);
    assert_eq!(ended(&mut p), 1);
    assert!(p.loading().loaded);
}

#[test]
fn a_script_from_elsewhere_has_been_loaded_even_if_it_was_ended() {
    let html = "<!doctype html>
        <script>const loaded = s => console.log('loaded', s.src.split('/').pop());</script>
        <script src=endless.js onload=loaded(this)></script>
        <script src=a.js onload=loaded(this)></script>
        <script src=endless.js?2 async onload=loaded(this)></script>
        <script src=b.js async onload=loaded(this)></script>
        <script src=c.js defer onload=loaded(this)></script>";
    let mut p = page(hasty(1000), html);
    let mut all = said(&mut p);
    all.sort();
    let names = ["a.js", "b.js", "c.js", "endless.js", "endless.js?2"];
    let mut wanted: Vec<String> = names.iter().map(|n| format!("loaded {n}")).collect();
    wanted.splice(0..0, ["a.js", "b.js", "c.js"].map(String::from));
    assert_eq!(all, wanted);
    assert!(p.loading().loaded);
}

#[test]
fn scripts_that_came_along_with_an_endless_one_have_their_turn() {
    let html = "<!doctype html><body><script>
        const all = document.createDocumentFragment();
        for (const text of ['for (;;);', 'console.log(1)', 'console.log(2)']) {
            const s = document.createElement('script');
            s.textContent = text;
            all.append(s, document.createElement('p'));
        }
        document.body.append(all);
        console.log('not reached');
    </script><script>console.log(document.querySelectorAll('p').length);</script>";
    let mut p = page(hasty(1000), html);
    let mut all = said(&mut p);
    all.sort();
    assert_eq!(all, ["1", "2", "3"]);
}

#[test]
fn a_script_is_not_forgotten_when_what_runs_before_it_is_ended() {
    // The job runs when the parser has come to the second script.
    let html = "<!doctype html><body><script>
        customElements.define('x-a', class extends HTMLElement {
            connectedCallback() { Promise.resolve().then(() => { for (;;); }); }
        });
    </script><x-a id=x class=y><script>console.log(x.className, x.parentNode.localName);</script></x-a>
    <script>console.log('last');</script>";
    let wanted = ["y body", "last"];
    let mut p = asked(html, (wanted, 1));
    assert_eq!(said(&mut p), wanted);
}

#[test]
fn an_element_whose_constructor_never_ends_stays_in_its_place() {
    let html = "<!doctype html><body><script>
        customElements.define('x-a', class extends HTMLElement {
            constructor() { super(); for (;;); }
        });
    </script><p></p><x-a id=x class=y>text</x-a><p></p>
    <script>console.log(document.body.children[2] === x, x.className, x.textContent);</script>";
    let wanted = ["true y text"];
    let mut p = asked(html, (wanted, 1));
    assert_eq!(said(&mut p), wanted);
}

#[test]
fn the_other_observers_and_frames_have_their_turn() {
    let html = "<!doctype html><body><script>
        new MutationObserver(() => { for (;;); }).observe(document.body, { childList: true });
        new MutationObserver(r => console.log('records', r.length)).observe(document.body, { childList: true });
        document.body.append('a', 'b');
        requestAnimationFrame(() => { for (;;); });
        requestAnimationFrame(() => console.log('frame'));
    </script>";
    let wanted = ["records 1", "frame"];
    let mut p = asked(html, (wanted, 2));
    assert_eq!(said(&mut p), wanted);
    assert_eq!(ended(&mut p), 2);
}

#[test]
fn the_program_can_have_the_page_back_as_often_as_it_likes() {
    let options = Options {
        pulse: Some(Rc::new(|| true)),
        patience: Duration::from_secs(600),
        ..Options::default()
    };
    let html = "<!doctype html>".to_string()
        + &"<script>try { for (;;); } finally { console.log('no'); }</script>".repeat(5)
        + "<script>/^(a+)+$/.test('a'.repeat(60) + 'b');</script>"
        + "<script>console.log('next');</script>";
    let mut p = page(options, &html);
    assert_eq!(said(&mut p), ["next"]);
    assert_eq!(ended(&mut p), 6);
    assert_eq!(p.eval("1 + 1").as_deref(), Ok("2"));
}

#[test]
fn a_script_that_takes_all_memory_is_the_last_one() {
    let options = Options {
        heap: 24 << 20,
        patience: Duration::from_secs(600),
        ..Options::default()
    };
    let html = "<!doctype html><script>
        const all = [];
        try { for (;;) all.push({ a: all.length + 'x' }); } catch {} finally { console.log('no'); }
    </script><script>console.log('next');</script>";
    let mut p = page(options, html);
    assert_eq!(said(&mut p), [""; 0]);
    assert_eq!(p.step(Duration::ZERO), Status::Stopped);
}

/// What is said on a page, and what it has asked for.
fn told_and_asked(options: Options, html: &str) -> (String, Vec<String>) {
    struct Heard(Scripts, Rc<RefCell<Vec<String>>>);
    impl Net for Heard {
        fn start(&mut self, id: u64, request: Request) {
            let name = request.url.rsplit('/').next().unwrap_or("").to_string();
            self.1.borrow_mut().push(name);
            self.0.start(id, request);
        }
        fn cancel(&mut self, id: u64) {
            self.0.cancel(id);
        }
        fn poll(&mut self, wait: Duration) -> Option<(u64, Arrival)> {
            self.0.poll(wait)
        }
        fn busy(&self) -> bool {
            self.0.busy()
        }
    }
    let asked = Rc::new(RefCell::new(Vec::new()));
    let net = Heard(Scripts::default(), asked.clone());
    let mut p = LivePage::new("https://example.com/", options, Box::new(net));
    // It comes in parts, the later ones when the scripts are off already.
    let (one, two) = html.split_once("<!-- -->").unwrap_or((html, ""));
    p.read(one);
    rest(&mut p);
    p.read(two);
    p.end();
    rest(&mut p);
    assert_eq!(p.step(Duration::ZERO), Status::Stopped);
    assert!(p.loading().loaded);
    let page = p.page();
    let body = page.dom.body(page.doc()).unwrap();
    let mut text = String::new();
    for n in page.dom.descendants(body) {
        let is_script = page
            .dom
            .parent(n)
            .map(|p| page.dom.is_html(p, &"script".into()));
        if let (Data::Text(t), Some(false)) = (&page.dom.node(n).data, is_script) {
            text += t.to_string().trim();
        }
    }
    let asked = asked.borrow().clone();
    (text, asked)
}
const FILLS: &str = "var l = []; for (;;) l.push({ a: [1] })";

#[test]
fn what_comes_after_the_script_that_took_all_memory_can_be_read() {
    let options = || Options {
        heap: 12 << 20,
        patience: Duration::from_secs(600),
        early: true,
        ..Options::default()
    };
    let rest = "<p>b</p><script>console.log('next')</script><p>c</p>
        <x-a><p>d</p></x-a><script src=never.js></script><script src=late.js async></script>
        <img src=e.png><!-- --><p>f</p><link rel=stylesheet href=g.css><p>h</p>
        <script>console.log('last')</script><p>i";
    let html = format!("<!doctype html><body><p>a</p><script>{FILLS}</script>{rest}");
    let (text, asked) = told_and_asked(options(), &html);
    assert_eq!(text, "abcdfhi");
    // Not even those that were asked for ahead run now.
    let new: Vec<&str> = asked.iter().map(|a| &**a).collect();
    assert!(new.contains(&"e.png") && new.contains(&"g.css"), "{new:?}");
    assert!(new.iter().filter(|a| **a == "never.js").count() <= 1);
    // The same within text that a script writes.
    let written = format!("document.write('<p>j</p><script>{FILLS}</' + 'script><p>k</p>')");
    let html = format!("<!doctype html><body><p>a</p><script>{written}</script>{rest}");
    let (text, _) = told_and_asked(options(), &html);
    assert_eq!(text, "ajkbcdfhi");
}

#[test]
fn what_comes_after_the_third_endless_script_can_be_read() {
    let html = format!(
        "<!doctype html><body>{}<p>b</p><!-- --><p>c</p>",
        "<script>for (;;);</script><p>a</p>".repeat(4)
    );
    assert_eq!(told_and_asked(hasty(20), &html).0, "aaaabc");
}

#[test]
fn a_document_in_xml_is_read_on_as_well() {
    let html = format!("<html xmlns='http://www.w3.org/1999/xhtml'><body><p>a</p><script>{FILLS}</script><p>b</p><script>console.log('next')</script><p>c</p></body></html>");
    let options = Options {
        heap: 12 << 20,
        patience: Duration::from_secs(600),
        ..Options::default()
    };
    let mut p = LivePage::new(
        "https://example.com/",
        options,
        Box::new(Scripts::default()),
    );
    p.set_type("application/xhtml+xml");
    p.read(&html);
    p.end();
    rest(&mut p);
    let page = p.page();
    let text = page.dom.text_of(page.doc()).to_string();
    assert!(text.starts_with('a') && text.ends_with('c'), "{text}");
}

// ---- Layouts that are broken off ----

const ALL_KINDS: &str = "<!doctype html><style>
    body{width:600px;margin:3px} .f{display:flex;gap:4px;flex-wrap:wrap} .f>*{flex:1 1 90px}
    .g{display:grid;grid-template-columns:auto 1fr minmax(40px,2fr);gap:3px} .m{columns:3}
    .s{grid-column:span 2;display:grid;grid-template-columns:subgrid} td{padding:2px}
    .l{float:left;width:30%} .a{position:relative} .a>*{position:absolute;right:5px;bottom:10%}
    .i{display:inline-block;vertical-align:middle;width:min-content} p::first-letter{font-size:30px}
    p::before{content:counter(n);counter-increment:n} .k{container-type:inline-size}
    @container (width < 300px){.k p{color:red;padding-left:9px}} .v{writing-mode:vertical-rl;height:90px}
    </style><div class=l><iframe id=f style='width:50%;height:60px'></iframe>beside <b>it</b><p>low</p></div>
    <table border=1><caption>name</caption><tr><td rowspan=2>one<td style='vertical-align:bottom'>two <i>and</i>
    <td><div style='height:50%'>half</div><p>tall<br>tall<br>tall</p><tr><td colspan=2 style='height:80px;vertical-align:middle'>
    <p>mid</p>dle<div class=a><span>up</span></div></table>
    <section style='margin:9px 0'><div style='margin:12px 0'><div style='margin:20px 0'><div></div></div>
    <div style='margin:15px'></div></div></section><div class=f><p>some words here</p><div class=g><i>a</i><b>b b b</b><div class=s><u>c</u><s>d d</s></div>
    <table><tr><td>in<td>it</table></div><div class=k><p>k k k k</p></div></div>
    <div class=m><p>many words that go on for more than one line of a column</p><ul><li>x<li>y</ul></div>
    <div class='a v'><p>v v v<span class=i>in <em>side of it</em></span></p><div class=f>o<b>p</b></div></div>";

fn all_places(p: &mut LivePage) -> String {
    p.eval(
        "[...document.body.querySelectorAll('*'), ...f.contentDocument.querySelectorAll('p,b,i')].map(e => [e.localName, ...[...e.getClientRects()]
            .map(r => [r.x, r.y, r.width, r.height].map(x => x.toFixed(2)).join(' '))].join(' | ')).join('\\n')",
    )
    .expect("it tells")
}
/// Breaks the work off after so many steps, again and again until it is done.
/// Tells how often that was.
fn in_pieces(p: &mut LivePage, steps: &mut dyn FnMut() -> u32) -> usize {
    for n in 0.. {
        let left = Rc::new(std::cell::Cell::new(steps()));
        crate::boxes::try_to_break_off(&mut p.vm, left.clone());
        if left.get() > 0 {
            return n;
        }
    }
    0
}
/// Letters that get wider when the test says so.
#[derive(Debug)]
struct Stretched(Rc<std::cell::Cell<f32>>);
impl kobo_flow::Fonts for Stretched {
    fn metrics(&self, font: &kobo_flow::style::Font) -> kobo_flow::Metrics {
        kobo_flow::Average.metrics(font)
    }
    fn width(&self, font: &kobo_flow::style::Font, text: &str) -> f32 {
        kobo_flow::Average.width(font, text) * self.0.get()
    }
}
#[test]
fn a_layout_that_is_broken_off_anywhere_is_gone_on_with() {
    let wide = Rc::new(std::cell::Cell::new(1.0));
    let full = || {
        wide.set(1.0);
        let options = Options {
            width: 640,
            height: 700,
            fonts: Some(Rc::new(Stretched(wide.clone()))),
            ..Options::default()
        };
        let mut p = page(options, ALL_KINDS);
        let frame = "f.contentDocument.body.innerHTML = '<p>some words in <b>a frame</b> <i>of its own</i></p>'";
        p.eval(frame).expect("it is filled");
        p
    };
    let narrow = "document.querySelectorAll('.f,table,.v').forEach(e => e.style.width = '340px')";
    let as_before = "document.querySelectorAll('.f,table,.v').forEach(e => e.style.width = '')";
    let wanted = all_places(&mut full());
    let mut other = full();
    all_places(&mut other);
    other.eval(narrow).expect("it changes");
    wide.set(1.5);
    crate::boxes::fonts_changed(other.page());
    let other = all_places(&mut other);
    assert_ne!(wanted, other);
    let (mut p, mut first) = (full(), 1);
    // Until the work is done before it can be broken off, both ways.
    let mut whole = 0;
    while whole < 2 {
        whole = 0;
        for (change, width, wanted) in [(narrow, 1.5, &other), (as_before, 1.0, &wanted)] {
            p.eval(change).expect("it changes");
            wide.set(width);
            crate::boxes::fonts_changed(p.page());
            let mut at = [first, u32::MAX].into_iter();
            let cuts = in_pieces(&mut p, &mut || at.next().unwrap_or(u32::MAX));
            whole += usize::from(cuts == 0);
            assert_eq!(
                &all_places(&mut p),
                wanted,
                "broken off after {first} steps"
            );
        }
        first += 1;
    }
    assert!(first > 150, "there were only {first} steps");
}

/// Letters that take a while to measure, so that a small page takes long.
#[derive(Debug)]
struct Slow;
impl kobo_flow::Fonts for Slow {
    fn metrics(&self, font: &kobo_flow::style::Font) -> kobo_flow::Metrics {
        kobo_flow::Average.metrics(font)
    }
    fn width(&self, font: &kobo_flow::style::Font, text: &str) -> f32 {
        std::thread::sleep(Duration::from_micros(500));
        kobo_flow::Average.width(font, text)
    }
}
#[test]
fn a_script_that_waits_for_a_long_layout_can_be_ended_and_the_page_is_still_laid_out() {
    let html = "<!doctype html><style>b:nth-child(3n){padding:1px} b{display:inline-block}</style><body><script>
        const all = '<div><b>a</b><b>b</b><b>c</b></div>'.repeat(100);
        const box = document.body.appendChild(document.createElement('main'));
        box.innerHTML = all;
    </script><script>
        const high = box.offsetHeight;
        console.log('no');
    </script><script>console.log('next');</script>";
    let options = |pulse: Option<kobo_js::watch::Pulse>| Options {
        fonts: Some(Rc::new(Slow)),
        patience: Duration::from_secs(600),
        pulse,
        ..Options::default()
    };
    // It is asked for the first time when the layout has begun.
    let mut p = LivePage::new(
        "https://example.com/",
        options(Some(Rc::new(|| true))),
        Box::new(Scripts::default()),
    );
    let (first, rest_of_it) = html.split_at(html.find("</script><script>").unwrap_or(0) + 9);
    p.vm.set_pulse(None);
    p.read(first);
    p.vm.set_pulse(Some(Rc::new(|| true)));
    p.read(rest_of_it);
    p.end();
    rest(&mut p);
    assert_eq!(said(&mut p), ["next"], "{:?}", p.page().console);
    assert_eq!(ended(&mut p), 1);
    p.vm.set_pulse(None);
    let mut other = page(options(None), html);
    for ask in ["box.offsetHeight", "box.children[99].lastChild.offsetTop"] {
        let high = other.eval(ask).expect("it tells");
        assert_ne!(high, "0");
        assert_eq!(p.eval(ask), Ok(high));
    }
}

#[test]
fn the_size_of_a_frame_is_not_asked_for_while_styles_are_owed() {
    // The window of one without a box has no size, whatever its styles say.
    let html = "<!doctype html><style>.b p { color: red } iframe { width: 40px }</style>
        <iframe id=f srcdoc='<p>in it' style='display:none'></iframe>";
    let mut p = page(with_boxes(), &format!("{html}{}", "<p>x</p>".repeat(20)));
    p.eval("document.body.offsetHeight; const last = document.body.lastElementChild;")
        .expect("it is laid out");
    let color = "f.contentWindow.innerWidth + getComputedStyle(last).color";
    assert_eq!(p.eval(color).as_deref(), Ok("0rgb(0, 0, 0)"));
    p.eval("document.body.className = 'b'").expect("it changes");
    let mut steps = [1].into_iter();
    let cuts = in_pieces(&mut p, &mut || steps.next().unwrap_or(u32::MAX));
    assert_eq!(cuts, 1);
    assert_eq!(p.eval(color).as_deref(), Ok("0rgb(255, 0, 0)"));
}

fn with_boxes() -> Options {
    Options {
        fonts: Some(Rc::new(kobo_flow::Average)),
        ..Options::default()
    }
}
/// Makes a change, breaks off the work on it after so many steps, and does that
/// with one step more each time until the work is done before. Then the page is
/// asked, each time, and has to answer the same.
fn after_each_step(p: &mut LivePage, changes: [&str; 2], ask: &str, all: bool) -> usize {
    let mut answers: [Option<String>; 2] = [None, None];
    let (mut first, mut whole) = (u32::MAX, 0);
    while whole < 2 {
        whole = 0;
        for (change, wanted) in changes.iter().zip(&mut answers) {
            p.eval(change).expect("it changes");
            if all {
                crate::css::cascade::forget_values(p.page());
            }
            let mut at = [first, u32::MAX].into_iter();
            let cuts = in_pieces(p, &mut || at.next().unwrap_or(u32::MAX));
            whole += usize::from(cuts == 0 && first != u32::MAX);
            let answer = p.eval(ask).expect("it answers");
            let wanted = wanted.get_or_insert_with(|| answer.clone());
            assert_eq!(&answer, wanted, "broken off after {first} steps");
        }
        first = first.wrapping_add(1).max(1);
    }
    let [one, other] = answers;
    assert_ne!(one, other, "the change shows");
    first as usize
}
#[test]
fn a_frame_hears_of_what_it_missed_when_the_layout_was_broken_off_before_it() {
    let html = "<p>some words</p><p>more</p><iframe id=f></iframe>";
    let mut p = page(with_boxes(), html);
    let fill = "f.contentDocument.body.innerHTML = '<p>words in <b>a frame</b></p>'";
    p.eval(fill).expect("it is filled");
    let set = |width: &str| format!("f.contentDocument.querySelector('p').style.width = '{width}'");
    let ask = "String(f.contentDocument.querySelector('p').offsetWidth)";
    after_each_step(&mut p, [&set("90px"), &set("60px")], ask, true);
}
#[test]
fn rules_that_hang_on_a_container_are_asked_again_after_the_change_was_broken_off() {
    let html = "<style>.y{--x:2} @container style(--x:2){i{letter-spacing:3px}}</style>
        <div><i>a</i><div><i>b</i></div></div><p><i>c</i></p>";
    let mut p = page(with_boxes(), html);
    let set = |name: &str| {
        format!("document.querySelectorAll('div,p').forEach(e => e.className = '{name}')")
    };
    let ask = "[...document.querySelectorAll('i')].map(
        e => getComputedStyle(e).letterSpacing).join()";
    let steps = after_each_step(&mut p, [&set("y"), &set("")], ask, false);
    assert!(steps > 6, "there were only {steps} steps");
}
#[test]
fn a_sheet_that_arrives_later_is_listed_where_its_element_stands() {
    let html = "<head><style>p{color:red}</style></head><body><script>
        const names = () => [...document.styleSheets].map(s => s.ownerNode.localName).join();
        const l = document.createElement('link');
        l.rel = 'stylesheet'; l.href = 'a.css';
        l.onload = () => console.log(names());
        document.head.prepend(l);
        console.log(names());
        </script>";
    let mut p = page(Options::default(), html);
    let lines = said(&mut p);
    assert_eq!(lines, ["style", "link,style"]);
}
#[test]
fn a_script_that_reads_a_long_list_is_looked_at_on_its_way() {
    let html = "<!doctype html><style></style><p style='color:red;--a:1'>a</p><script>
        const sheet = document.styleSheets[0];
        for (let i = 0; i < 1000; i++) sheet.insertRule('.c' + i + '{top:0}', i);
        const every = l => { const all = []; for (let i = 0; i < l.length; i++) all.push(l[i]);
            return all };
    </script>";
    let mut p = page(with_boxes(), html);
    let asked = Rc::new(std::cell::Cell::new(0));
    let count = asked.clone();
    p.vm.set_pulse(Some(Rc::new(move || {
        count.set(count.get() + 1);
        false
    })));
    p.vm.set_pulse_always(true);
    let rules = "var r = every(sheet.cssRules); r.length + r[0].selectorText + r[999].selectorText";
    assert_eq!(p.eval(rules).as_deref(), Ok("1000.c0.c999"));
    assert!(asked.get() > 5, "asked {} times", asked.get());
    p.vm.set_pulse_always(false);
    p.vm.set_pulse(None);
    // And the names in a style, which are put together when somebody asks.
    let names = "const e = document.querySelector('p'), c = getComputedStyle(e);
        [every(e.style) + '', e.style[2], every(c).length == c.length, every(c).at(-1),
         [...c] + '' == every(c), c[c.length], c.item(0) == c[0]].join()";
    let said = "color,--a,,true,--a,true,,true";
    assert_eq!(p.eval(names).as_deref(), Ok(said));
}
#[test]
fn a_change_that_is_broken_off_does_not_come_back_by_the_size_of_a_frame() {
    let html = "<!doctype html><style>.y b{color:red}</style><body><script>
        const f = document.createElement('iframe');
        f.style.display = 'none';
        document.body.append(f);
        const inner = f.contentDocument.body;
        document.body.insertAdjacentHTML('beforeend', '<p><b>a</b></p>'.repeat(20));
        const color = e => getComputedStyle(e).color;
        color(inner); color(document.querySelector('b'));
    </script>";
    let mut p = page(with_boxes(), html);
    p.vm.set_pulse(Some(Rc::new(|| true)));
    p.vm.set_pulse_always(true);
    let change = "document.body.className = 'y'; color(document.querySelector('b'))";
    let _ = p.eval(change);
    p.vm.set_pulse_always(false);
    p.vm.set_pulse(None);
    let color = p.eval("color(document.querySelector('b'))");
    assert_eq!(color.as_deref(), Ok("rgb(255, 0, 0)"));
}
#[test]
fn a_page_that_is_never_done_still_gets_what_it_asked_for_and_is_drawn() {
    let html = "<!doctype html><script>
        onmessage = () => postMessage(1, '*');
        postMessage(1, '*');
        (function again() { setTimeout(again) })();
        requestAnimationFrame(() => console.log('drawn'));
        const s = document.createElement('script');
        s.src = 'late.js';
        document.documentElement.append(s);
    </script>";
    let net = Box::new(Scripts::default());
    let options = Options {
        frame: Duration::ZERO,
        ..hasty(4000)
    };
    let mut p = LivePage::new("https://example.com/", options, net);
    p.read(html);
    p.end();
    for _ in 0..1000 {
        p.step(Duration::ZERO);
    }
    let mut all = said(&mut p);
    all.sort();
    assert_eq!(all, ["drawn", "late.js"]);
}
