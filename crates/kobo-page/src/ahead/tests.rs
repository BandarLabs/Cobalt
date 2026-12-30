use crate::live::{LivePage, Options, Status};
use crate::net::{Arrival, Head, Net, Rank, Request};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

/// Keeps what was asked for, with its rank, and answers when it is told to.
#[derive(Clone, Default)]
struct Line(Rc<RefCell<State>>);
#[derive(Default)]
struct State {
    asked: Vec<(Rank, String)>,
    open: Vec<(u64, String)>,
    ready: VecDeque<(u64, Arrival)>,
}
impl Net for Line {
    fn start(&mut self, id: u64, r: Request) {
        let mut s = self.0.borrow_mut();
        let name = r.url.rsplit('/').next().unwrap_or("").to_string();
        s.asked.push((r.rank, name.clone()));
        s.open.push((id, name));
    }
    fn cancel(&mut self, id: u64) {
        self.0.borrow_mut().open.retain(|a| a.0 != id);
    }
    fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
        self.0.borrow_mut().ready.pop_front()
    }
    fn busy(&self) -> bool {
        let s = self.0.borrow();
        !s.open.is_empty() || !s.ready.is_empty()
    }
}
impl Line {
    fn answer(&self, file: &str, body: &str) {
        let mut s = self.0.borrow_mut();
        let at = s.open.iter().position(|a| a.1 == file);
        let (id, url) = s.open.remove(at.expect("somebody asked for it"));
        let head = Head {
            status: 200,
            url: format!("https://example.com/a/{url}"),
            ..Head::default()
        };
        s.ready.extend([
            (id, Arrival::Head(head)),
            (id, Arrival::Data(body.into())),
            (id, Arrival::Done),
        ]);
    }
    fn asked(&self, rank: Rank) -> String {
        let s = self.0.borrow();
        let of = s.asked.iter().filter(|a| a.0 == rank);
        of.map(|a| a.1.as_str()).collect::<Vec<_>>().join(" ")
    }
}
fn open(pieces: &[&str], early: bool) -> (LivePage, Line) {
    let line = Line::default();
    let options = Options {
        early,
        fonts: Some(Rc::new(kobo_flow::Average)),
        ..Options::default()
    };
    let mut p = LivePage::new("https://example.com/a/", options, Box::new(line.clone()));
    for t in pieces {
        p.read(t);
    }
    (p, line)
}
fn settle(p: &mut LivePage) {
    loop {
        p.first_screen();
        if p.step(Duration::ZERO) != Status::Busy {
            return;
        }
    }
}

const PAGE: &str = "<!-- <script src=no.js></script> --><title><script src=no.js></title>
    <script src=a.js></script><script>'<link rel=stylesheet href=no.css>'</script>
    <script src='b.js?x&amp;y'></script><link href=\"a.css\" rel=\"preload stylesheet\">
    <link rel=stylesheet href=no.css media=print><noscript><link rel=stylesheet href=no.css></noscript>
    <script async src=no.js></script><body data-x='<script src=no.js></script>'><script src=c.js></script>";

#[test]
fn what_nothing_can_go_on_without_is_asked_for_while_a_script_is_awaited() {
    let (mut p, net) = open(&[PAGE], true);
    assert_eq!(net.asked(Rank::First), "a.js b.js?x&y a.css");
    assert_eq!(net.asked(Rank::Usual), "c.js");
    // Its words are the same, so it is asked for once, and what came before
    // the page wanted it is not lost.
    net.answer("c.js", "document.title += 'c'");
    net.answer("b.js?x&y", "document.title += 'b'");
    settle(&mut p);
    assert_eq!(p.page().console, Vec::<String>::new());
    net.answer("a.js", "document.title = 'a'");
    net.answer("a.css", "p { color: red }");
    p.end();
    settle(&mut p);
    assert_eq!(p.eval("document.title").expect("runs"), "abc");
    assert_eq!(
        p.eval("document.styleSheets[0].cssRules.length")
            .expect("runs"),
        "1"
    );
    assert_eq!(net.asked(Rank::First), "a.js b.js?x&y a.css");
    assert_eq!(net.asked(Rank::Later), "no.css no.js");
}

#[test]
fn text_that_comes_in_any_pieces_is_looked_through_like_the_whole() {
    let whole = open(&[PAGE], true).1.asked(Rank::First);
    for cut in (0..PAGE.len()).filter(|c| PAGE.is_char_boundary(*c)) {
        let (_, net) = open(&[&PAGE[..cut], &PAGE[cut..]], true);
        assert_eq!(net.asked(Rank::First), whole, "cut at {cut}");
    }
    let each: Vec<&str> = PAGE.split_inclusive(|_: char| true).collect();
    assert_eq!(open(&each, true).1.asked(Rank::First), whole);
}

#[test]
fn nothing_is_asked_for_ahead_when_the_program_does_not_want_it() {
    let (_, net) = open(&[PAGE], false);
    assert_eq!(net.asked(Rank::First), "a.js");
}

#[test]
fn what_nobody_comes_for_is_given_up_at_the_end_of_the_document() {
    let html = "<script src=a.js></script><script src=b.js></script>";
    let (mut p, net) = open(&[html], true);
    net.answer("a.js", "document.write('<!--')");
    p.end();
    settle(&mut p);
    assert_eq!(net.asked(Rank::First), "a.js b.js");
    assert!(!net.busy());
    assert!(p.loading().loaded);
}

#[test]
fn pictures_come_last_and_addresses_are_those_of_the_base_of_the_page() {
    let html = "<base href=/b/><img src=p.png><script src=a.js></script>";
    let (_, net) = open(&[html], true);
    assert_eq!(net.asked(Rank::First), "a.js");
    assert_eq!(net.asked(Rank::Picture), "p.png");
    assert!(Rank::First < Rank::Seen && Rank::Seen < Rank::Font);
    assert!(Rank::Font < Rank::Usual);
    assert!(Rank::Usual < Rank::Later && Rank::Later < Rank::Picture);
}

/// How many of forty sheets have been asked for at first, after each of five
/// has come, and once the script before them all is there.
fn sheets_asked_for_with(sheet: &str) -> Vec<usize> {
    let links = |n| format!("<link rel=stylesheet href={n}.css>");
    let html = "<script src=a.js></script>".to_string() + &(0..40).map(links).collect::<String>();
    let (mut p, net) = open(&[&html], true);
    let asked = |net: &Line| net.0.borrow().asked.len() - 1;
    let mut all = vec![asked(&net)];
    for n in 0..5 {
        net.answer(&format!("{n}.css"), sheet);
        settle(&mut p);
        all.push(asked(&net));
    }
    // The page takes what lies here, and the rest can come.
    net.answer("a.js", "");
    settle(&mut p);
    all.push(asked(&net));
    all
}

#[test]
fn few_files_are_under_way_ahead_and_little_of_them_is_kept_until_the_page_takes_it() {
    assert_eq!(
        sheets_asked_for_with("p { color: red }"),
        [8, 9, 10, 11, 12, 13, 40]
    );
    let large = format!("/*{}*/", "x".repeat(400_000));
    assert_eq!(sheets_asked_for_with(&large), [8, 9, 10, 10, 10, 10, 40]);
}

#[test]
fn a_link_that_says_again_what_it_is_does_not_load_again() {
    let page = "<link id=l rel=preload as=style href=one.css onload=\"this.rel='stylesheet'\">\
        <p id=p>Text";
    let (mut p, line) = open(&[page], false);
    p.end();
    let asked = || {
        let s = line.0.borrow();
        s.asked.iter().map(|a| a.1.clone()).collect::<Vec<_>>()
    };
    settle(&mut p);
    line.answer("one.css", "p { color: red }");
    settle(&mut p);
    assert_eq!(asked(), ["one.css"]);
    let mut run = |script: &str| {
        p.eval(script).unwrap();
        settle(&mut p);
        asked().len()
    };
    for name in ["rel", "href", "as"] {
        assert_eq!(
            run(&format!(
                "l.setAttribute('{name}', l.getAttribute('{name}'))"
            )),
            1
        );
    }
    assert_eq!(run("l.crossOrigin = 'anonymous'; l.media = 'screen'"), 1);
    assert_eq!(run("l.href = 'two.css'"), 2);
}

#[test]
fn what_a_style_imports_is_asked_for_before_the_page_comes_to_it() {
    let page = "<script src=wait.js></script><style>/* @import 'no.css'; */ @charset \"x\";
        @import url( one.css );@import 'two.css' screen;@IMPORT url(\"three.css\") print;
        @layer a, b; @import url(four.css) layer(a);@import 'five.css'</style>
        <style>p {} @import 'late.css';</style><style>@import url(six.css</style>
        <style media=print>@import 'seven.css';</style>";
    let (_, line) = open(&[page], true);
    assert_eq!(line.asked(Rank::First), "wait.js one.css two.css five.css");
}
#[test]
fn an_import_that_ends_anywhere_does_no_harm() {
    let all = "@import url( 'ä;' ) ü;/**/@layer x;@import \"b\\\\\";";
    for (i, _) in all.char_indices() {
        super::imports(&all[..i]);
        super::imports(&format!("{}</style>", &all[..i]));
    }
}
