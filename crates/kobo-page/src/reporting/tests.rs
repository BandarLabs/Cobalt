use super::*;
use crate::frame_tests::shown_with;
use crate::net::{Arrival, Net, Request};
use crate::{LivePage, Options};
use std::cell::RefCell;
use std::time::Duration;

fn headers(all: &[(&str, &str)]) -> Vec<(String, String)> {
    all.iter().map(|h| (h.0.into(), h.1.into())).collect()
}
fn ends(url: &str, all: &[(&str, &str)]) -> Vec<(String, String)> {
    ends_of(url, &headers(all))
}

#[test]
fn a_safe_page_names_where_its_reports_go() {
    let says = [(
        "Reporting-Endpoints",
        "a=\"/r?x=1\", b=\"https://b.example/\"",
    )];
    let want = headers(&[
        ("a", "https://news.example/r?x=1"),
        ("b", "https://b.example/"),
    ]);
    assert_eq!(ends("https://news.example/in/page", &says), want);
    assert!(ends("http://news.example/in/page", &says).is_empty());
    let open = [("Reporting-Endpoints", "a=\"http://b.example/\", b=2")];
    assert!(ends("https://news.example/", &open).is_empty());
}

#[test]
fn the_older_header_counts_where_the_newer_one_is_missing() {
    let old = r#"{"group":"g","max_age":10,"endpoints":[{"url":"https://b.example/r"}]},
        {"max_age":10,"endpoints":[{"url":"/own"}]},
        {"group":"gone","max_age":0,"endpoints":[{"url":"/gone"}]}"#;
    let want = headers(&[
        ("g", "https://b.example/r"),
        ("default", "https://news.example/own"),
    ]);
    let page = "https://news.example/";
    assert_eq!(ends(page, &[("Report-To", old)]), want);
    let both = [("Report-To", old), ("Reporting-Endpoints", "a=\"/a\"")];
    assert_eq!(
        ends(page, &both),
        headers(&[("a", "https://news.example/a")])
    );
    for wrong in ["", "{", "[1]", "{\"group\":1}", "{\"a\":\"\\u00\"}"] {
        assert!(ends(page, &[("Report-To", wrong)]).is_empty());
    }
}

#[test]
fn a_report_is_written_as_json_whatever_stands_in_it() {
    let body = vec![
        ("b", Says::Text("\"\\\n\u{1}é".into())),
        ("a", Says::Number(3.0)),
        ("c", Says::Nothing),
        ("d", Says::Truth(true)),
    ];
    let report = Report::new("test", "https://a.example/".into(), body);
    let mut out = String::new();
    report.write("me", &mut out);
    let want = "{\"age\":0,\"body\":{\"a\":3,\"b\":\"\\\"\\\\\\n\\u0001é\",\"c\":null,\"d\":true},\
        \"type\":\"test\",\"url\":\"https://a.example/\",\"user_agent\":\"me\"}";
    assert_eq!(out, want);
}

/// Keeps what is asked for, and answers nothing.
#[derive(Default)]
struct Notes(Rc<RefCell<Vec<Request>>>);
impl Net for Notes {
    fn start(&mut self, _: u64, request: Request) {
        self.0.borrow_mut().push(request);
    }
    fn cancel(&mut self, _: u64) {}
    fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
        None
    }
    fn busy(&self) -> bool {
        false
    }
}
fn asked(says: &[(&str, &str)], body: &str) -> Vec<Request> {
    let notes = Notes::default();
    let all = Rc::clone(&notes.0);
    let options = Options {
        headers: headers(says),
        ..Options::default()
    };
    let mut p = LivePage::new("https://example.com/in", options, Box::new(notes));
    p.read(&format!("<!doctype html><body>{body}"));
    p.end();
    for _ in 0..10 {
        p.run(Duration::from_millis(50));
    }
    let all = all.borrow().clone();
    all
}

#[test]
fn a_server_is_told_once_of_what_its_policy_has_refused() {
    let says = [(
        "Content-Security-Policy",
        "img-src 'none'; report-uri /told",
    )];
    let all = asked(&says, "<img src=/a.png><img src=/a.png>");
    assert_eq!(all.len(), 1);
    assert_eq!(
        (&*all[0].url, &*all[0].method),
        ("https://example.com/told", "POST")
    );
    let text = String::from_utf8(all[0].body.to_vec()).expect("text");
    assert!(text.starts_with("{\"csp-report\":{\"document-uri\":\"https://example.com/in\""));
    assert!(text.contains("\"blocked-uri\":\"https://example.com/a.png\""));
}

#[test]
fn a_named_address_goes_before_one_in_the_policy() {
    let says = [
        (
            "Content-Security-Policy-Report-Only",
            "script-src 'self'; report-uri /old; report-to new",
        ),
        ("Reporting-Endpoints", "new=\"/new\""),
    ];
    let all = asked(&says, "<script>1</script>");
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].url, "https://example.com/new");
    let kind = all[0].headers.iter().find(|h| h.0 == "Content-Type");
    assert_eq!(kind.map(|h| &*h.1), Some("application/reports+json"));
}

#[test]
fn a_page_reads_its_own_reports_in_the_order_they_came() {
    let body = "<script>var told = [];
        const see = (all, o) => told.push(o === last, ...all.map(r => r.type + ':' + r.body.effectiveDirective));
        eval('1');
        var last = new ReportingObserver(see, {buffered: true, types: ['csp-violation']});
        setTimeout(() => { last.observe(); eval('2'); }, 0)</script>";
    let options = Options {
        headers: headers(&[(
            "Content-Security-Policy-Report-Only",
            "script-src 'unsafe-inline'",
        )]),
        ..Options::default()
    };
    let (mut p, _) = shown_with(options, body, "");
    let told = p.eval("told.join()").unwrap_or_else(|e| format!("{e:?}"));
    let one = "csp-violation:script-src";
    assert!(told.starts_with(&format!("true,{one}")), "{told}");
    assert_eq!(told.matches(one).count(), 2);
}

#[test]
fn an_observer_that_stops_still_hears_of_what_was_there() {
    let body = "<script>var told = 0;
        const o = new ReportingObserver(all => told += all.length);
        o.observe(); eval('1'); setTimeout(() => o.disconnect(), 0)</script>";
    let options = Options {
        headers: headers(&[(
            "Content-Security-Policy-Report-Only",
            "script-src 'unsafe-inline'",
        )]),
        ..Options::default()
    };
    let (mut p, _) = shown_with(options, body, "");
    let told = p.eval("typeof o.takeRecords() + told");
    assert_eq!(told.unwrap_or_default(), "object1");
}
