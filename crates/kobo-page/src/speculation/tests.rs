use super::*;
use crate::live::{Frames, LivePage, Options};
use crate::net::Net;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

type Asked = Rc<RefCell<Vec<Request>>>;
/// Notes what it is asked for, and has the same page at every address but one.
struct Server {
    asked: Asked,
    ready: VecDeque<(u64, Arrival)>,
}
impl Net for Server {
    fn start(&mut self, id: u64, request: Request) {
        let is_early = request.headers.iter().any(|h| h.0 == "Sec-Purpose");
        let is_busy = is_early && request.url.contains("/busy");
        let head = Head {
            status: if is_busy { 503 } else { 200 },
            reason: String::new(),
            url: request.url.clone(),
            headers: vec![
                ("Content-Type".into(), "text/html".into()),
                ("No-Vary-Search".into(), "params=(\"from\")".into()),
            ],
        };
        self.asked.borrow_mut().push(request);
        let body = b"<p>next</p>".to_vec();
        let all = [Arrival::Head(head), Arrival::Data(body), Arrival::Done];
        self.ready.extend(all.into_iter().map(|a| (id, a)));
    }
    fn cancel(&mut self, id: u64) {
        self.ready.retain(|x| x.0 != id);
    }
    fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
        self.ready.pop_front()
    }
    fn busy(&self) -> bool {
        !self.ready.is_empty()
    }
}
fn settle(p: &mut LivePage) {
    for _ in 0..10 {
        p.run(Duration::from_millis(50));
    }
}
fn shown(speculation: bool, body: &str) -> (LivePage, Asked) {
    let options = Options {
        frames: Frames::All,
        popups: true,
        speculation,
        ..Options::default()
    };
    let asked = Asked::default();
    let net = Server {
        asked: Rc::clone(&asked),
        ready: VecDeque::new(),
    };
    let mut p = LivePage::new("https://a.example/", options, Box::new(net));
    p.read(&format!("<!doctype html><body>{body}"));
    p.end();
    settle(&mut p);
    (p, asked)
}
/// The paths that were asked for, with a mark on those that nobody went to yet.
fn paths(asked: &Asked) -> Vec<String> {
    let all = asked.borrow();
    let write = |r: &Request| {
        let path = r.url.replacen("https://a.example", "", 1);
        let is_early = r.headers.iter().any(|h| h.0 == "Sec-Purpose");
        path + if is_early { " early" } else { "" }
    };
    all.iter().map(write).collect()
}
fn rules(text: &str) -> String {
    format!("<script type=speculationrules>{text}</script>")
}

#[test]
fn a_program_that_does_not_want_it_fetches_nothing_early_and_says_so() {
    let text = rules(r#"{"prefetch": [{"urls": ["/next"]}]}"#);
    let (mut p, asked) = shown(false, &text);
    assert!(paths(&asked).is_empty());
    let told = p.eval("HTMLScriptElement.supports('speculationrules')");
    assert_eq!(told.expect("it is told"), "false");
}

#[test]
fn a_page_that_was_fetched_early_is_not_asked_for_again() {
    let text = rules(r#"{"tag": "a", "prefetch": [{"urls": ["/next", "/next#x"]}]}"#);
    let (mut p, asked) = shown(true, &text);
    assert_eq!(paths(&asked), ["/next early"]);
    let tag = asked.borrow()[0].headers.clone();
    assert!(tag.contains(&("Sec-Speculation-Tags".into(), "\"a\"".into())));
    p.eval("w = open('/next'); ''").expect("a window");
    settle(&mut p);
    assert_eq!(paths(&asked).len(), 1);
    let told = p.eval(
        "[w.document.body.textContent, w.location.pathname,
            w.performance.getEntriesByType('navigation')[0].deliveryType].join(' ')",
    );
    assert_eq!(
        told.expect("it is told"),
        "next /next navigational-prefetch"
    );
}

#[test]
fn the_server_can_say_that_one_page_does_for_several_addresses() {
    let text = rules(r#"{"prefetch": [{"urls": ["/next?a=1&from=here"]}]}"#);
    let (mut p, asked) = shown(true, &text);
    p.eval("w = open('/next?a=1&from=there'); ''")
        .expect("a window");
    settle(&mut p);
    assert_eq!(paths(&asked), ["/next?a=1&from=here early"]);
    let told = p.eval("w.location.search").expect("it is told");
    assert_eq!(told, "?a=1&from=there");
    p.eval("open('/next?a=2'); ''").expect("a window");
    settle(&mut p);
    assert_eq!(paths(&asked).last().map(String::as_str), Some("/next?a=2"));
}

#[test]
fn an_answer_that_is_no_page_is_not_shown_to_whoever_goes_there() {
    let text = rules(r#"{"prefetch": [{"urls": ["/busy"]}]}"#);
    let (mut p, asked) = shown(true, &text);
    p.eval("w = open('/busy'); ''").expect("a window");
    settle(&mut p);
    assert_eq!(paths(&asked), ["/busy early", "/busy"]);
}

#[test]
fn a_rule_for_links_is_for_those_that_can_be_seen_and_follows_the_page() {
    let body = rules(
        r#"{"prefetch": [{"where": {"and": [
            {"href_matches": "/books/*"}, {"not": {"selector_matches": ".no *"}}
        ]}, "eagerness": "immediate"}]}"#,
    ) + "<a href=/books/1>x</a><a href=/films/1>x</a><a href=/books/2 hidden>x</a>
        <p class=no><a href=/books/3>x</a></p><a id=late>x</a>";
    let (mut p, asked) = shown(true, &body);
    assert_eq!(paths(&asked), ["/books/1 early"]);
    p.eval("late.href = '/books/4'").expect("a change");
    settle(&mut p);
    assert_eq!(paths(&asked), ["/books/1 early", "/books/4 early"]);
}

#[test]
fn what_a_rule_wanted_goes_with_the_rule() {
    let text = rules(r#"{"prefetch": [{"urls": ["/next"]}]}"#);
    let (mut p, asked) = shown(true, &text);
    p.eval("document.querySelector('script').remove()")
        .expect("a change");
    settle(&mut p);
    p.eval("open('/next'); ''").expect("a window");
    settle(&mut p);
    assert_eq!(paths(&asked), ["/next early", "/next"]);
}

#[test]
fn a_link_that_asks_for_a_press_waits_for_one() {
    let body = rules(r#"{"prefetch": [{"where": {}}, {"source": "document"}]}"#)
        + "<a id=a href=/next>x</a>";
    let (mut p, asked) = shown(true, &body);
    assert!(paths(&asked).is_empty());
    p.act(|vm| {
        let p = &*page(vm);
        let link = p.dom.composed_subtree(p.doc()).find(|&n| is_link(p, n));
        link.map_or(Ok(()), |n| touched(vm, n, true))
    });
    settle(&mut p);
    assert_eq!(paths(&asked), ["/next early"]);
}

#[test]
fn a_server_can_have_what_was_fetched_early_thrown_away() {
    let text = rules(r#"{"prefetch": [{"urls": ["/next"]}]}"#);
    for (from, times) in [("https://a.example/", 2), ("https://b.example/", 1)] {
        let (mut p, asked) = shown(true, &text);
        p.act(|vm| {
            let head = Head {
                url: from.into(),
                headers: vec![("Clear-Site-Data".into(), "\"prefetchCache\"".into())],
                ..Head::default()
            };
            crate::clearing::came(vm, crate::windows::MAIN, "", &head, true);
            Ok(())
        });
        p.eval("open('/next'); ''").expect("a window");
        settle(&mut p);
        assert_eq!(paths(&asked).len(), times, "{from}");
    }
}

#[test]
fn a_link_to_a_page_that_the_rules_have_fetched_asks_for_nothing_more() {
    let text = rules(r#"{"prefetch": [{"urls": ["/next"]}]}"#);
    let (mut p, asked) = shown(true, &text);
    p.act(|vm| {
        page(vm).options.preloads = true;
        Ok(())
    });
    p.eval(
        "said = []; for (const to of ['/next', '/other']) {
            const l = document.createElement('link'); l.rel = 'prefetch'; l.href = to;
            l.onload = () => said.push(to); document.head.append(l) } ''",
    )
    .expect("two links");
    settle(&mut p);
    assert_eq!(paths(&asked), ["/next early", "/other early"]);
    assert_eq!(p.eval("said.sort().join()").expect("both"), "/next,/other");
}
