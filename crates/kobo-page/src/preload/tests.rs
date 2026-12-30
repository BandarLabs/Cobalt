use super::links;
use crate::live::{LivePage, Options, Status};
use crate::net::{Arrival, Head, Net, Request};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

/// Answers at once with the name of the file, and keeps what was asked for.
#[derive(Clone, Default)]
struct Line {
    asked: Rc<RefCell<Vec<Request>>>,
    ready: Rc<RefCell<VecDeque<(u64, Arrival)>>>,
}
fn name_of(url: &str) -> String {
    url.rsplit('/').next().unwrap_or("").into()
}
impl Net for Line {
    fn start(&mut self, id: u64, r: Request) {
        let name = name_of(&r.url);
        let kind = match name.rsplit('.').next() {
            Some("css") => "text/css",
            Some("js") => "text/javascript",
            _ => "text/plain",
        };
        let head = Head {
            status: 200,
            url: r.url.clone(),
            headers: vec![("Content-Type".into(), kind.into())],
            ..Head::default()
        };
        self.asked.borrow_mut().push(r);
        let all = match name.starts_with("lost") {
            true => vec![Arrival::Failed("nobody is there".into())],
            false => {
                let body = format!("/*{name}*/ ");
                let body = Arrival::Data(body.into_bytes());
                vec![Arrival::Head(head), body, Arrival::Done]
            }
        };
        self.ready
            .borrow_mut()
            .extend(all.into_iter().map(|a| (id, a)));
    }
    fn cancel(&mut self, id: u64) {
        self.ready.borrow_mut().retain(|a| a.0 != id);
    }
    fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
        self.ready.borrow_mut().pop_front()
    }
    fn busy(&self) -> bool {
        !self.ready.borrow().is_empty()
    }
}
impl Line {
    fn asked(&self) -> String {
        let all = self.asked.borrow();
        let all: Vec<String> = all.iter().map(|r| name_of(&r.url)).collect();
        all.join(" ")
    }
}
fn open(html: &str, preloads: bool, headers: &[(&str, &str)]) -> (LivePage, Line) {
    let line = Line::default();
    let headers = headers.iter().map(|h| (h.0.into(), h.1.into())).collect();
    let options = Options {
        preloads,
        headers,
        ..Options::default()
    };
    let mut p = LivePage::new("https://a.test/", options, Box::new(line.clone()));
    p.read("<!DOCTYPE html><script>said = []; hear = e => said.push(e.type)</script>");
    p.read(html);
    settle(&mut p);
    (p, line)
}
fn settle(p: &mut LivePage) {
    p.end();
    while p.step(Duration::ZERO) == Status::Busy {}
}
fn says(p: &mut LivePage, code: &str) -> String {
    let (Ok(v) | Err(v)) = p.eval(code);
    v
}
const HEARS: &str = "onload='hear(event)' onerror='hear(event)'";

#[test]
fn a_file_that_a_link_names_early_is_there_for_whoever_uses_it() {
    let page = "<link rel=preload as=script href=a.js><link rel=preload as=style href=b.css>\
        <link rel=preload as=fetch href=c.txt crossorigin><link rel=preload as=film href=d>\
        <link rel=preload as=script type=text/css href=e.js><body>";
    let (mut p, line) = open(page, true, &[]);
    assert_eq!(line.asked(), "a.js b.css c.txt");
    says(
        &mut p,
        "for (const [tag, set] of [['script', {src: 'a.js'}],
            ['link', {rel: 'stylesheet', href: 'b.css'}]]) {
            const e = Object.assign(document.createElement(tag), set)
            e.onload = e.onerror = hear
            document.body.append(e)
        }
        fetch('c.txt').then(r => r.text()).then(t => said.push(t))",
    );
    settle(&mut p);
    assert_eq!(line.asked(), "a.js b.css c.txt");
    let said = says(&mut p, "said.sort().join()");
    assert_eq!(said, "/*c.txt*/ ,load,load");
    // Once it is used up it is fetched again, and so is what is asked for in
    // another way.
    says(&mut p, "fetch('c.txt'); fetch('a.js')");
    settle(&mut p);
    assert_eq!(line.asked(), "a.js b.css c.txt c.txt a.js");
}
#[test]
fn a_link_hears_of_its_file_and_a_program_that_saves_fetches_no_other() {
    let page = format!(
        "<link rel=preload as=script href=a.js {HEARS}>\
        <link rel=preload as=script href=lost.js {HEARS}>\
        <link rel=preload as=script href=quiet.js><link rel=prefetch href=next.html>"
    );
    let (mut p, line) = open(&page, false, &[]);
    assert_eq!(line.asked(), "a.js lost.js");
    assert_eq!(says(&mut p, "said.join()"), "load,error");
    let (_, line) = open(&page, true, &[]);
    assert_eq!(line.asked(), "a.js lost.js quiet.js next.html");
}
#[test]
fn a_program_that_saves_has_a_page_loaded_once_the_sheet_it_waits_for_is_there() {
    let page = "<link rel=preload as=style href=a.css
        onload=\"this.onload = null; said.push('there'); this.rel = 'stylesheet'\">
        <script>onload = () => said.push(document.styleSheets.length)</script>";
    let (mut p, line) = open(page, false, &[]);
    assert_eq!(says(&mut p, "said.join()"), "there,1");
    assert_eq!(line.asked(), "a.css");
    // What another page may want is not fetched there, whoever hears of it.
    let (_, line) = open(
        &format!("<link rel=prefetch href=b.js {HEARS}>"),
        false,
        &[],
    );
    assert_eq!(line.asked(), "");
}
#[test]
fn a_file_for_the_next_page_is_fetched_again_only_from_another_address() {
    let (mut p, line) = open("<link id=l rel=prefetch href=a.js><body>", true, &[]);
    assert_eq!(line.asked(), "a.js");
    says(&mut p, "l.crossOrigin = 'anonymous'");
    settle(&mut p);
    assert_eq!(line.asked(), "a.js");
    says(&mut p, "l.href = 'b.js'");
    settle(&mut p);
    assert_eq!(line.asked(), "a.js b.js");
}
#[test]
fn a_file_that_is_not_the_one_described_is_of_no_use_to_anybody() {
    let page = format!(
        "<link rel=preload as=script href=a.js {HEARS} \
        integrity=sha256-Bu681KMnQ15RYHFvsYdWumweeFAw0hJDTFt9seErghA=><body>"
    );
    let (mut p, line) = open(&page, true, &[]);
    assert_eq!(says(&mut p, "said.join()"), "error");
    says(
        &mut p,
        "s = document.createElement('script'); s.src = 'a.js'; s.onload = s.onerror = hear;
        document.body.append(s)",
    );
    settle(&mut p);
    assert_eq!(says(&mut p, "said.join()"), "error,error");
    assert_eq!(line.asked(), "a.js");
}
#[test]
fn a_module_that_is_named_early_is_the_one_that_is_imported() {
    let page = format!("<link rel=modulepreload href=m.js {HEARS}>");
    let (mut p, line) = open(&page, true, &[]);
    says(&mut p, "import('./m.js').then(() => said.push('there'))");
    settle(&mut p);
    assert_eq!(says(&mut p, "said.join()"), "load,there");
    assert_eq!(line.asked(), "m.js");
}
#[test]
fn the_headers_of_a_page_name_files_too_and_its_rules_hold_for_them() {
    let link = "</a.js>; rel=preload; as=script, </b.js>;as=script;nonce=\"n\";rel=preload";
    let headers = [
        ("Content-Security-Policy", "script-src 'nonce-n'"),
        ("Link", link),
    ];
    let (_, line) = open("", true, &headers);
    assert_eq!(line.asked(), "b.js");
    let (_, line) = open("", false, &headers);
    assert_eq!(line.asked(), "");
}
#[test]
fn a_header_of_links_is_read_whatever_stands_in_its_quotes() {
    let all = links("<a>; rel=\"preload; x, \\\"y\" ; as = script ,junk, <b,c>;rel=next;rel=no,<");
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(
        all,
        [
            (
                "a".into(),
                vec![pair("rel", "preload; x, \"y"), pair("as", "script")]
            ),
            ("b,c".into(), vec![pair("rel", "next")]),
        ]
    );
    for bad in [
        "",
        "<",
        "<>;",
        "<a>;=",
        "<a>;b=\"",
        "<a>;b=\"\\",
        "<ä>;ß=ü;",
    ] {
        links(bad);
    }
}
