//! Tests of the network as a page sees it, with hosts the shared test suite
//! does not have: one that cannot wait, one that follows redirects by itself,
//! and one that a page over https must be kept away from.

use crate::net::{Arrival, Head, Net, Request};
use crate::{LivePage, Options};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

type Asked = Rc<RefCell<Vec<Request>>>;
/// Answers every request at once, and remembers them.
struct Host {
    answer: fn(&Request) -> Head,
    asked: Asked,
    ready: VecDeque<(u64, Arrival)>,
}
impl Net for Host {
    fn start(&mut self, id: u64, r: Request) {
        self.ready.push_back((id, Arrival::Head((self.answer)(&r))));
        self.ready.push_back((id, Arrival::Data(b"body".to_vec())));
        self.ready.push_back((id, Arrival::Done));
        self.asked.borrow_mut().push(r);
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
fn head(status: u16, url: &str, headers: &[(&str, &str)]) -> Head {
    Head {
        status,
        reason: String::new(),
        url: url.into(),
        headers: headers.iter().map(|h| (h.0.into(), h.1.into())).collect(),
    }
}
/// What the page's variable `out` is after a script, and what was asked for.
fn after(script: &str, answer: fn(&Request) -> Head) -> (String, Vec<Request>) {
    let asked = Asked::default();
    let host = Host {
        answer,
        asked: asked.clone(),
        ready: VecDeque::new(),
    };
    let mut p = LivePage::new("https://a.test/dir/", Options::default(), Box::new(host));
    p.read(&format!(
        "<!doctype html><script>var out = []; {script}</script>"
    ));
    p.end();
    p.run(Duration::from_millis(200));
    let out = p.eval("out.join(' ')").unwrap_or_else(|e| format!("{e:?}"));
    let asked = asked.borrow().clone();
    (out, asked)
}

#[test]
fn an_answer_that_a_host_followed_to_another_site_needs_leave_from_there() {
    let script = "fetch('x').then(r => out.push('read'), e => out.push(e.name));";
    let (out, _) = after(script, |_| head(200, "https://b.test/x", &[]));
    assert_eq!(out, "TypeError");
    let (out, _) = after(script, |_| {
        let leave = [("Access-Control-Allow-Origin", "*")];
        head(200, "https://b.test/x", &leave)
    });
    assert_eq!(out, "read");
}

#[test]
fn a_synchronous_request_fails_where_the_host_cannot_wait() {
    let script = "
        const x = new XMLHttpRequest();
        x.open('GET', 'x', false);
        try { x.send(); } catch (e) { out.push(e.name, x.readyState, x.status); }";
    let (out, _) = after(script, |r| head(200, &r.url, &[]));
    assert_eq!(out, "NetworkError 4 0");
}

#[test]
fn a_page_that_came_safely_does_not_load_from_where_others_listen() {
    let script = "fetch('http://a.test/x').catch(e => out.push(e.name));";
    let (out, asked) = after(script, |r| head(200, &r.url, &[]));
    assert_eq!(out, "TypeError");
    assert!(asked.is_empty());
}

#[test]
fn a_name_and_password_do_not_go_along_to_another_site() {
    let script = "
        fetch('x', { headers: { Authorization: 'secret', Other: 'o' } })
            .then(r => out.push(r.redirected), e => out.push(e.name));";
    let (out, asked) = after(script, |r| {
        if r.url.starts_with("https://a.test/") {
            return head(302, &r.url, &[("Location", "https://b.test/y")]);
        }
        let leave = [
            ("Access-Control-Allow-Origin", "*"),
            ("Access-Control-Allow-Headers", "other"),
        ];
        head(200, &r.url, &leave)
    });
    assert_eq!(out, "true");
    let has = |r: &Request| {
        r.headers
            .iter()
            .any(|h| h.0.eq_ignore_ascii_case("authorization"))
    };
    let sent: Vec<bool> = asked.iter().map(has).collect();
    assert_eq!(sent, [true, false, false]);
}

#[test]
fn a_script_cannot_send_headers_that_are_not_its_own_to_say() {
    let script = "
        fetch('x', { headers: { Cookie: 'c', Host: 'h', 'Sec-A': 's', A: 'a' } });";
    let (_, asked) = after(script, |r| head(200, &r.url, &[]));
    let names = ["cookie", "host", "sec-a", "a"];
    let sent = names.map(|n| asked[0].headers.iter().any(|h| h.0.eq_ignore_ascii_case(n)));
    assert_eq!(sent, [false, false, false, true]);
}

#[test]
fn a_script_that_says_it_is_none_does_not_run_when_its_site_means_it() {
    let script = "
        for (const src of ['strict', 'lax']) {
            const s = document.createElement('script');
            s.src = src;
            s.onload = () => out.push(src);
            s.onerror = () => out.push('no-' + src);
            document.head.append(s);
        }";
    let (out, _) = after(script, |r| {
        let strict = r.url.ends_with("strict");
        let list = [
            ("Content-Type", "text/plain"),
            ("X-Content-Type-Options", "nosniff"),
        ];
        head(200, &r.url, &list[..if strict { 2 } else { 1 }])
    });
    assert_eq!(out, "no-strict lax");
}

#[test]
fn what_is_sent_only_to_tell_somebody_says_so() {
    let script = "fetch('/news').then(() => {
        navigator.sendBeacon('https://b.test/seen', 'x');
        fetch('https://b.test/gone', {keepalive: true, mode: 'no-cors'}) })";
    let (_, asked) = after(script, |r| head(200, &r.url, &[]));
    let all: Vec<_> = asked.iter().map(|r| (r.url.as_str(), r.report)).collect();
    let is = |a: &str| all.iter().find(|r| r.0.ends_with(a)).map(|r| r.1);
    assert_eq!(
        ["/news", "/seen", "/gone"].map(is),
        [false, true, true].map(Some),
        "{all:?}"
    );
}
