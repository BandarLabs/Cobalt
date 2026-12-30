use crate::live::{LivePage, Loading, Options, Status};
use crate::net::{Arrival, Head, Net, Request};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

/// A network that says nothing until the test does.
#[derive(Default)]
struct Slow {
    asked: Vec<(u64, String)>,
    ready: VecDeque<(u64, Arrival)>,
}
#[derive(Clone, Default)]
struct Line(Rc<RefCell<Slow>>);
impl Net for Line {
    fn start(&mut self, id: u64, request: Request) {
        self.0.borrow_mut().asked.push((id, request.url));
    }
    fn cancel(&mut self, id: u64) {
        self.0.borrow_mut().asked.retain(|a| a.0 != id);
    }
    fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
        self.0.borrow_mut().ready.pop_front()
    }
    fn busy(&self) -> bool {
        let s = self.0.borrow();
        !s.asked.is_empty() || !s.ready.is_empty()
    }
}
impl Line {
    fn answer_as(&self, file: &str, status: u16, kind: &str, body: &str) {
        let mut s = self.0.borrow_mut();
        let at = s.asked.iter().position(|a| a.1.ends_with(file));
        let (id, url) = s
            .asked
            .remove(at.unwrap_or_else(|| panic!("nobody asked for {file}")));
        let head = Head {
            status,
            reason: String::new(),
            url,
            headers: vec![("Content-Type".into(), kind.into())],
        };
        s.ready.extend([
            (id, Arrival::Head(head)),
            (id, Arrival::Data(body.into())),
            (id, Arrival::Done),
        ]);
    }
    fn answer(&self, file: &str, body: &str) {
        self.answer_as(file, 200, "text/javascript", body);
    }
    fn asked(&self) -> Vec<String> {
        let name = |u: &String| u.rsplit('/').next().unwrap_or("").to_string();
        self.0.borrow().asked.iter().map(|a| name(&a.1)).collect()
    }
}

fn open(html: &str) -> (LivePage, Line) {
    let line = Line::default();
    let url = "https://example.com/dir/page.html";
    let mut p = LivePage::new(url, Options::default(), Box::new(line.clone()));
    p.read(html);
    p.end();
    settle(&mut p);
    (p, line)
}
/// Does all that can be done without another answer.
fn settle(p: &mut LivePage) {
    while p.step(Duration::ZERO) == Status::Busy {}
}
fn value(p: &mut LivePage, source: &str) -> String {
    let source = format!("String({source})");
    p.eval(&source).expect("runs").trim_matches('"').to_string()
}

#[test]
fn the_text_behind_a_script_is_read_once_the_script_has_come() {
    let (mut p, net) = open("<p>one<script src=a.js></script><p>two");
    assert_eq!(value(&mut p, "document.querySelectorAll('p').length"), "1");
    let so_far = Loading {
        scripts: 1,
        ..Loading::default()
    };
    assert_eq!(p.loading(), so_far);
    net.answer("a.js", "seen = document.body.textContent");
    settle(&mut p);
    assert_eq!(
        value(&mut p, "seen + document.body.textContent"),
        "oneonetwo"
    );
    assert!(p.loading().loaded);
}

#[test]
fn scripts_run_when_their_kind_says_whatever_comes_first() {
    let (mut p, net) = open(concat!(
        "<script>log = []; onload = () => log.push('load');",
        "document.onreadystatechange = () => log.push(document.readyState)</script>",
        "<script defer src=d1.js></script><script async src=a.js></script>",
        "<script defer src=d2.js></script><script>log.push('inline')</script>",
    ));
    net.answer("d2.js", "log.push('d2')");
    settle(&mut p);
    net.answer("d1.js", "log.push('d1')");
    settle(&mut p);
    assert!(!p.loading().loaded, "an async script still holds the end");
    net.answer("a.js", "log.push('a')");
    settle(&mut p);
    let all = "inline,interactive,d1,d2,a,complete,load";
    assert_eq!(value(&mut p, "log"), all);
}

#[test]
fn inserted_scripts_keep_their_order_only_when_they_are_not_async() {
    let (mut p, net) = open(concat!(
        "<script>log = []; for (const [name, async] of [['1', false], ['2', false], ['3', true]]) {",
        "const s = document.createElement('script'); s.src = name + '.js'; s.async = async;",
        "document.head.append(s) }</script>",
    ));
    for name in ["3", "2", "1"] {
        net.answer(&format!("{name}.js"), &format!("log.push({name})"));
        settle(&mut p);
    }
    assert_eq!(value(&mut p, "log"), "3,1,2");
}

#[test]
fn a_module_runs_after_all_it_imports_has_come() {
    let (mut p, net) = open(concat!(
        "<script type=importmap>{\"imports\": {\"two\": \"./lib/2.js\"}}</script>",
        "<script type=module src=1.js></script>",
    ));
    net.answer("1.js", "import {b} from 'two'; import d from './x.json' with {type: 'json'}; globalThis.out = b + d.c + import.meta.url");
    settle(&mut p);
    assert_eq!(net.asked(), ["2.js", "x.json"], "asked for at once");
    net.answer("2.js", "export let b = 'b'");
    settle(&mut p);
    assert_eq!(value(&mut p, "typeof out"), "undefined");
    assert!(!p.loading().loaded);
    net.answer_as("x.json", 200, "application/json", "{\"c\": 3}");
    settle(&mut p);
    assert_eq!(value(&mut p, "out"), "b3https://example.com/dir/1.js");
    assert!(p.loading().loaded);
}

#[test]
fn an_import_that_failed_can_be_tried_again() {
    let (mut p, net) = open("<script>log = []; get = () => import('./m.js').then(m => log.push(m.x), e => log.push(e.name)); get()</script>");
    assert!(p.loading().loaded, "the page does not wait for it");
    net.answer_as("m.js", 404, "text/javascript", "");
    settle(&mut p);
    value(&mut p, "get()");
    settle(&mut p);
    net.answer("m.js", "export let x = 5");
    settle(&mut p);
    assert_eq!(value(&mut p, "log"), "TypeError,5");
}

#[test]
fn a_file_that_is_not_the_one_expected_does_not_run() {
    let good = "sha256-ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0=";
    let (mut p, net) = open(&format!(
        "<script>abc = log = ''; f = e => log += e.type + ' '</script>\
         <script src=1.js integrity='{good}' onload=f(event) onerror=f(event)></script>\
         <script src=2.js integrity='{good}' onload=f(event) onerror=f(event)></script>"
    ));
    net.answer("1.js", "abc");
    settle(&mut p);
    net.answer("2.js", "abc = 1");
    settle(&mut p);
    assert_eq!(value(&mut p, "log + abc"), "load error ");
}

#[test]
fn an_error_tells_the_line_and_column_in_the_file_of_the_page() {
    let (mut p, _) = open(concat!(
        "<script>onerror = (...a) => log = a.slice(1, 4)</script>\n",
        "<p>\n<b></b> <script>let a;\n  nothing.here</script>",
    ));
    let place = "https://example.com/dir/page.html,4,3";
    assert_eq!(value(&mut p, "log"), place);
}

#[test]
fn what_a_script_writes_is_read_before_what_follows_it() {
    let (mut p, net) = open(concat!(
        "<body><script>document.write('<i>1</i><script src=w.js><\\/script><i>3</i>')</script>",
        "<i>4</i>",
    ));
    assert_eq!(
        value(&mut p, "document.body.lastChild.src"),
        "https://example.com/dir/w.js"
    );
    net.answer("w.js", "document.write('<i>2</i>')");
    settle(&mut p);
    let text = "[...document.querySelectorAll('i')].map(i => i.textContent)";
    assert_eq!(value(&mut p, text), "1,2,3,4");
}

#[test]
fn a_page_in_xml_runs_its_scripts_and_those_in_drawings() {
    let line = Line::default();
    let url = "https://example.com/a.xhtml";
    let mut p = LivePage::new(url, Options::default(), Box::new(line));
    p.set_type("application/xhtml+xml");
    p.read_bytes(b"<html xmlns='http://www.w3.org/1999/xhtml'><body><script>n = 1 &lt; 2</scr");
    p.read_bytes(b"ipt><svg xmlns='http://www.w3.org/2000/svg'><script>n += '!'</script></svg></body></html>");
    p.end();
    settle(&mut p);
    assert_eq!(
        value(&mut p, "n + document.contentType"),
        "true!application/xhtml+xml"
    );
    assert!(p.loading().loaded);
}

#[test]
fn a_drawing_in_a_page_holds_scripts_too() {
    let (mut p, _) =
        open("<svg><script>n = document.currentScript.parentNode.nodeName</script></svg>");
    assert_eq!(value(&mut p, "n"), "svg");
}

#[test]
fn the_contents_of_a_template_belong_to_no_page_and_run_nothing() {
    let (mut p, _) = open("<template><script>ran = 1</script><b>x</b></template>");
    let t = "document.querySelector('template')";
    assert_eq!(value(&mut p, "typeof ran"), "undefined");
    assert_eq!(value(&mut p, &format!("{t}.childNodes.length")), "0");
    assert_eq!(
        value(&mut p, &format!("{t}.content.ownerDocument.defaultView")),
        "null"
    );
    assert_eq!(
        value(
            &mut p,
            &format!("{t}.cloneNode(true).content.lastChild.outerHTML")
        ),
        "<b>x</b>"
    );
    value(
        &mut p,
        &format!("document.body.append({t}.content.cloneNode(true))"),
    );
    assert_eq!(value(&mut p, "ran"), "1");
}
#[test]
fn streamed_markup_waits_for_its_own_scripts_and_not_for_those_of_others() {
    let (mut p, line) = open("<div id=a></div><div id=b></div><script>log = []</script>");
    p.eval(
        "var into = id => document.getElementById(id).streamHTMLUnsafe({runScripts: true}).getWriter();
        var a = into('a'), b = into('b');
        a.write('<p>1</p><script defer src=last.js></script><script src=slow.js></script><p>2</p>');
        b.write('<p>3</p><script>log.push(\"b\")</script><p>4');
        a.close().then(() => log.push('closed'));",
    )
    .expect("runs");
    settle(&mut p);
    let shown = "[...document.querySelectorAll('p')].map(p => p.textContent)";
    assert_eq!(value(&mut p, shown), "1,3,4");
    assert_eq!(value(&mut p, "log"), "b");
    line.answer("last.js", "log.push('last')");
    settle(&mut p);
    assert_eq!(value(&mut p, "log"), "b");
    line.answer("slow.js", "log.push('slow')");
    settle(&mut p);
    assert_eq!(value(&mut p, "log"), "b,slow,closed,last");
    assert_eq!(value(&mut p, shown), "1,2,3,4");
}
#[test]
fn what_a_filter_drops_from_streamed_markup_is_never_seen_nor_fetched() {
    let (mut p, line) = open("<div id=a></div>");
    p.eval(
        "var seen = [];
        new MutationObserver(l => l.forEach(r => r.addedNodes.forEach(n => seen.push(n.nodeName))))
            .observe(document.getElementById('a'), {childList: true, subtree: true});
        var w = document.getElementById('a').streamHTMLUnsafe({runScripts: true, sanitizer:
            {removeElements: ['section', 'script'], replaceWithChildrenElements: ['span']}}).getWriter();
        w.write('<section><img src=x.png><b>1</b></section><span>2<i>3</i></span>');
        w.write('<script src=x.js></script>4');
        w.close();",
    )
    .expect("runs");
    settle(&mut p);
    assert_eq!(
        value(&mut p, "document.getElementById('a').innerHTML"),
        "2<i>3</i>4"
    );
    assert_eq!(value(&mut p, "seen"), "#text,I,#text,#text");
    assert!(line.asked().is_empty());
}
#[test]
fn a_stream_nobody_can_write_to_any_more_goes_away() {
    let (mut p, _) = open("<div id=a></div>");
    p.eval("for (let i = 0; i < 20; i++) document.getElementById('a').streamAppendHTML().getWriter().write('<p>x'); 0")
        .expect("runs");
    settle(&mut p);
    p.vm.collect_garbage();
    assert_eq!(p.page().part::<crate::streaming::Streaming>().count(), 0);
}
#[test]
fn handlers_in_markup_given_to_an_element_work_and_scripts_in_its_shadow_trees_run_when_asked_to() {
    let (mut p, _) = open("<div id=a></div>");
    p.eval(
        "var log = [], a = document.getElementById('a');
        a.innerHTML = '<p onclick=\"log.push(1)\">';
        a.firstChild.click();
        var part = '<p onclick=\"log.push(2)\"><span><template shadowrootmode=open>'
            + '<script>log.push(3)</scr' + 'ipt></template></span>';
        a.setHTMLUnsafe(part);
        a.firstChild.click();
        a.setHTMLUnsafe(part, {runScripts: true});",
    )
    .expect("runs");
    assert_eq!(value(&mut p, "log"), "1,2,3");
}

#[test]
fn a_style_has_failed_when_a_sheet_it_brings_in_is_missing_or_is_no_sheet() {
    let (mut p, net) = open("<!doctype html><script>told = []</script>");
    p.eval(
        "for (const name of ['good', 'missing', 'other']) {
            const s = document.createElement('style');
            s.textContent = `@import '${name}.css'; p { color: red }`;
            s.onload = s.onerror = e => told.push(name + ' ' + e.type);
            document.head.append(s);
        }",
    )
    .expect("runs");
    settle(&mut p);
    net.answer_as("good.css", 200, "text/css", "");
    net.answer_as("missing.css", 404, "text/css", "");
    net.answer_as("other.css", 200, "text/plain", "");
    settle(&mut p);
    let told = "good load,missing error,other error";
    assert_eq!(value(&mut p, "told"), told);
    let still = "getComputedStyle(document.body.appendChild(document.createElement('p'))).color";
    assert_eq!(value(&mut p, still), "rgb(255, 0, 0)");
}

#[test]
fn a_sheet_fetched_ahead_is_told_of_and_then_used_without_asking_again() {
    let (mut p, net) = open(concat!(
        "<link rel=preload as=style href=a.css onload=\"this.onload=null;this.rel='stylesheet'\">",
        "<link rel=preload as=style href=quiet.css><link rel=preload href=no.css onload='bad()'>",
        "<link rel=preload as=font href=b.woff onload='late=1' onerror='failed=1'>",
        "<p>x<script>ran = 1</script>",
    ));
    // The parser does not wait, and what nobody listens for is not fetched.
    assert_eq!(value(&mut p, "ran"), "1");
    assert_eq!(net.asked(), ["a.css", "b.woff"]);
    let size = "getComputedStyle(document.querySelector('p')).fontSize";
    assert_eq!(value(&mut p, size), "16px");
    net.answer_as("a.css", 200, "text/css", "p { font-size: 30px }");
    settle(&mut p);
    assert_eq!(net.asked(), ["b.woff"]);
    assert_eq!(value(&mut p, size), "30px");
    net.answer_as("b.woff", 200, "font/woff", "");
    settle(&mut p);
    assert_eq!(value(&mut p, "late + document.readyState"), "1complete");
}

#[test]
fn the_end_of_a_page_is_told_when_the_sheets_in_its_body_are_there() {
    let script = "<script>log = []; addEventListener('DOMContentLoaded',
        () => log.push(getComputedStyle(document.body).fontSize))</script>";
    // Nobody waits for one in the head, as long as no script comes after it.
    let (mut p, _net) = open(&format!("{script}<link rel=stylesheet href=a.css><body>x"));
    assert_eq!(value(&mut p, "log"), "16px");
    for (status, size) in [(200, "30px"), (404, "16px")] {
        let (mut p, net) = open(&format!("{script}<body><link rel=stylesheet href=a.css>x"));
        assert_eq!(value(&mut p, "log"), "");
        net.answer_as("a.css", status, "text/css", "body { font-size: 30px }");
        settle(&mut p);
        assert_eq!(
            value(&mut p, "log + document.readyState"),
            format!("{size}complete")
        );
    }
    // An element of the page's own, for which the parser stops, changes nothing.
    let own = "<script>customElements.define('x-a', class extends HTMLElement {})</script>";
    let html = format!("{script}{own}<body><link rel=stylesheet href=a.css><x-a>x</x-a>");
    let (mut p, net) = open(&html);
    assert_eq!(value(&mut p, "log"), "");
    net.answer_as("a.css", 200, "text/css", "body { font-size: 30px }");
    settle(&mut p);
    assert_eq!(value(&mut p, "log"), "30px");
}

#[test]
fn a_style_element_that_comes_in_pieces_is_looked_at_once_when_it_is_closed() {
    let net = Box::new(Line::default());
    let mut p = LivePage::new("https://example.com/", Options::default(), net);
    p.read("<!DOCTYPE html><p id=a>x</p><style>");
    for i in 0..4 {
        // Each piece could be a sheet of its own as far as it goes.
        p.read(&format!("#a {{ order: {i} }} /* {} */", "x".repeat(40_000)));
        settle(&mut p);
        assert_eq!(value(&mut p, "document.styleSheets.length"), "0");
    }
    p.read("</style><script>was = getComputedStyle(a).order</script><style>#a { top: 1px");
    settle(&mut p);
    assert_eq!(value(&mut p, "was"), "3");
    // The end of the document closes it as well.
    p.end();
    settle(&mut p);
    let said = "document.styleSheets.length + getComputedStyle(a).top";
    assert_eq!(value(&mut p, said), "21px");
    // From then on it is told of whenever a script changes it.
    let said = "(document.querySelector('style').textContent = '#a { order: 7 }',
        getComputedStyle(a).order)";
    assert_eq!(value(&mut p, said), "7");
    let said = "(document.querySelector('style').firstChild.data = '#a { order: 8 }',
        getComputedStyle(a).order)";
    assert_eq!(value(&mut p, said), "8");
}

#[test]
fn a_style_element_counts_wherever_the_parser_leaves_it() {
    let (mut p, _) = open("<div id=a></div>");
    for (i, html) in [
        "<style>#a { order: N }</style>",
        "<style>#a { order: N }",
        "<svg><style>#a { order: N }</style></svg>",
        "<svg><style>#a { order: N }",
        "<svg><g><style>#a { order: N }</g></svg>",
        "<table><style>#a { order: N }</style></table>",
        "<svg><desc><style>#a { order: N }</style></svg>",
    ]
    .iter()
    .enumerate()
    {
        let html = html.replace('N', &(i + 1).to_string());
        let put = format!("(a.innerHTML = '{html}', getComputedStyle(a).order)");
        assert_eq!(value(&mut p, &put), (i + 1).to_string(), "{html}");
        let change = "(a.querySelector('style').textContent = '#a { order: 90 }',
            getComputedStyle(a).order)";
        assert_eq!(value(&mut p, change), "90", "{html}");
        let mut whole = LivePage::new(
            "https://example.com/",
            Options::default(),
            Box::new(Line::default()),
        );
        whole.read(&format!("<!DOCTYPE html><div id=a></div>{html}"));
        whole.end();
        settle(&mut whole);
        let order = value(&mut whole, "getComputedStyle(a).order");
        assert_eq!(order, (i + 1).to_string(), "{html}");
    }
}

#[test]
fn a_style_element_the_document_was_cut_off_in_counts_and_can_be_changed() {
    let net = Box::new(Line::default());
    let mut p = LivePage::new("https://example.com/", Options::default(), net);
    p.read("<!DOCTYPE html><p id=a>x</p><style>#a { order: 1 }");
    settle(&mut p);
    p.end();
    settle(&mut p);
    assert_eq!(value(&mut p, "getComputedStyle(a).order"), "1");
    let said = "(document.querySelector('style').textContent = '#a { order: 2 }',
        getComputedStyle(a).order)";
    assert_eq!(value(&mut p, said), "2");
}
