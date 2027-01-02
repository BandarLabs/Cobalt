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
fn a_stream_as_a_body_is_refused_late_enough_to_be_called_off_first() {
    let script = "
        const send = (to, signal, cancel) => fetch(to, {
            method: 'POST', duplex: 'half', signal, body: new ReadableStream({cancel})});
        const c = new AbortController();
        send('x', c.signal, why => out.push('stream:' + why)).catch(e => out.push(e));
        c.abort('enough');
        send('x').catch(e => out.push(e.name));
        send('data:,kept').then(r => r.text()).then(t => out.push(t));";
    let (out, asked) = after(script, |r| head(200, &r.url, &[]));
    let mut out: Vec<_> = out.split(' ').collect();
    out.sort_unstable();
    assert_eq!(out, ["TypeError", "enough", "kept", "stream:enough"]);
    assert!(asked.is_empty());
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

#[test]
fn only_automatic_revalidation_reuses_the_saved_body() {
    let script = "(async () => {
        const first = await fetch('item');
        out.push(first.status, await first.text());
        const next = await fetch('item');
        out.push(next.status, next.headers.get('x-rechecked'), await next.text());
        const explicit = await fetch('item', {headers: {'If-None-Match': 'abc'}});
        out.push(explicit.status);
    })()";
    let (out, asked) = after(script, |r| {
        if r.headers
            .iter()
            .any(|h| h.0.eq_ignore_ascii_case("if-none-match") && h.1 == "abc")
        {
            head(304, &r.url, &[("X-Rechecked", "yes")])
        } else {
            head(200, &r.url, &[("ETag", "abc")])
        }
    });
    assert_eq!(asked.len(), 3);
    assert_eq!(out, "200 body 200 yes body 304");
}

#[test]
fn fetch_cache_modes_respect_credentials_and_no_store() {
    let script = "(async () => {
        for (const cache of ['default','force-cache','only-if-cached','reload','default']) {
            const r = await fetch('item', {mode: 'same-origin', cache});
            out.push(await r.text());
        }
        for (const [path, credentials] of [['item','omit'], ['private','same-origin']]) {
            if (path === 'private') await (await fetch(path)).text();
            try {
                await fetch(path, {mode: 'same-origin', credentials, cache:'only-if-cached'});
            } catch (e) { out.push(e.name); }
        }
    })()";
    let (out, asked) = after(script, |r| {
        let value = if r.url.ends_with("/private") {
            "no-store"
        } else {
            "max-age=3600"
        };
        head(200, &r.url, &[("Cache-Control", value)])
    });
    assert_eq!(out, "body body body body body TypeError TypeError");
    assert_eq!(asked.len(), 3);
}

#[test]
fn wildcard_exposure_respects_credentials_and_never_exposes_cookies() {
    let script = "(async () => {
        for (const credentials of ['omit','include']) {
            const r = await fetch('https://b.test/item', {credentials});
            out.push(r.headers.has('X-Test'), r.headers.has('Set-Cookie'), r.headers.has('*'));
        }
    })()";
    let (out, _) = after(script, |r| {
        head(
            200,
            &r.url,
            &[
                ("Access-Control-Allow-Origin", "https://a.test"),
                ("Access-Control-Allow-Credentials", "true"),
                ("Access-Control-Expose-Headers", "*"),
                ("X-Test", "shown"),
                ("*", "literal"),
                ("Set-Cookie", "k=v"),
            ],
        )
    });
    assert_eq!(out, "true false true false false true");
}

#[test]
fn cached_fetches_do_not_cross_header_range_or_origin_boundaries() {
    let script = "(async () => {
        const original = { 'X-Variant': 'first' };
        await (await fetch('item', {headers:original})).text();
        for (const [url, headers] of [['item', {'X-Variant':'second'}],
            ['item', { ...original, Range: 'bytes=7-' }],
            ['https://b.test/dir/item', original]]) {
            try {
                await fetch(url, {mode:'same-origin', cache:'only-if-cached', headers});
                out.push('unexpected');
            } catch (e) { out.push(e.name); }
        }
        const hit = await fetch('item', {mode:'same-origin', cache:'only-if-cached', headers:original});
        out.push(await hit.text());
    })()";
    let (out, asked) = after(script, |r| {
        let says = [("Cache-Control", "max-age=600"), ("Vary", "x-variant")];
        head(200, &r.url, &says)
    });
    assert_eq!(out, "TypeError TypeError TypeError body");
    assert_eq!(asked.len(), 1);
}

#[test]
fn a_kept_answer_goes_only_by_the_headers_that_its_server_names() {
    let script = "(async () => {
        for (const n of ['1', '2']) {
            const r = await fetch('item', {headers: {'X-Number': n}});
            out.push(await r.text());
        }
        const part = await fetch('item', {headers: {Range: 'bytes=1-2'}});
        out.push(part.status, part.headers.get('content-range'), await part.text());
    })()";
    let (out, asked) = after(script, |r| {
        head(200, &r.url, &[("Cache-Control", "max-age=600")])
    });
    assert_eq!(out, "body body 206 bytes 1-2/4 od");
    assert_eq!(asked.len(), 1);
}

#[test]
fn an_answer_that_is_a_little_old_is_shown_while_a_new_one_is_asked_for() {
    let script = "(async () => {
        await (await fetch('item')).text();
        for (let i = 0; i < 2; i++) out.push(await (await fetch('item')).text());
    })()";
    let (out, asked) = after(script, |r| {
        let says = "max-age=0, stale-while-revalidate=60";
        head(200, &r.url, &[("Cache-Control", says)])
    });
    assert_eq!(out, "body body");
    assert!(asked.len() >= 2);
}

#[test]
fn what_is_to_be_sent_later_waits_for_its_time_and_can_be_called_off() {
    let script = "const c = new AbortController();
        const no = fetchLater('/no', {activateAfter: 0, signal: c.signal});
        c.abort();
        const yes = fetchLater('/yes', {activateAfter: 0, method: 'POST', body: 'x'});
        const kept = fetchLater('/kept');
        out.push(yes.activated);
        setTimeout(() => out.push(no.activated, yes.activated, kept.activated), 50)";
    let (out, asked) = after(script, |r| head(200, &r.url, &[]));
    assert_eq!(out, "false false true false");
    let all: Vec<_> = asked.iter().map(|r| (r.url.as_str(), r.report)).collect();
    assert_eq!(all, [("https://a.test/yes", true)]);
}

#[test]
fn only_so_much_may_wait_to_be_sent_later_to_one_server() {
    let script = "const name = (f) => { try { f(); return 'fine' } catch (e) { return e.name } };
        const body = 'x'.repeat(40000), to = (u) => () => fetchLater(u, {method: 'POST', body});
        out.push(name(to('/a')), name(to('/b')), name(to('https://b.test/')),
            name(() => fetchLater('http://b.test/')), name(() => fetchLater('/', {activateAfter: -1})),
            name(() => fetchLater()), name(() => fetchLater('/', {signal: AbortSignal.abort()})))";
    let (out, _) = after(script, |r| head(200, &r.url, &[]));
    assert_eq!(
        out,
        "fine QuotaExceededError fine TypeError RangeError TypeError AbortError"
    );
}

#[test]
fn a_beacon_says_when_it_cannot_be_sent() {
    let script = "const send = (u, n) => navigator.sendBeacon(u, 'x'.repeat(n));
        out.push(send('/a', 40000), send('/b', 40000), send('/c', 20000),
            send('http://b.test/', 1))";
    let (out, asked) = after(script, |r| head(200, &r.url, &[]));
    assert_eq!(out, "true false true false");
    assert_eq!(asked.len(), 2, "{asked:?}");
}

#[test]
fn an_answer_that_is_not_what_its_server_says_is_refused() {
    let script = "const get = async (u) => { try { return await (await fetch(u)).text() } catch { return 'no' } };
        (async () => out.push(await get('/good'), await get('/bad'), await get('/plain')))()";
    let (out, _) = after(script, |r| {
        let says = match r.url.as_str() {
            "https://a.test/good" => "sha-256=:Iw2DWNyOiJC0xY3utikS7i8gNXrpKlzIYbmOaP4xrLU=:",
            "https://a.test/bad" => "sha-256=:AAAA:",
            _ => "none",
        };
        head(200, &r.url, &[("Unencoded-Digest", says)])
    });
    assert_eq!(out, "body no body");
}

#[test]
fn a_page_can_take_only_files_that_it_has_described() {
    let options = Options {
        headers: vec![(
            "Integrity-Policy".into(),
            "blocked-destinations=(script style)".into(),
        )],
        ..Options::default()
    };
    let asked = Asked::default();
    let host = Host {
        answer: |r| head(200, &r.url, &[]),
        asked: asked.clone(),
        ready: VecDeque::new(),
    };
    let mut p = LivePage::new("https://a.test/", options, Box::new(host));
    p.read(
        "<!doctype html><script>var out = []; const add = (o) => {
            const s = Object.assign(document.createElement('script'), o);
            s.onload = () => out.push('came'); s.onerror = () => out.push('not');
            document.head.append(s) };
        add({async: false, src: '/bare.js'});
        add({async: false, src: '/closed.js', integrity: 'sha256-Iw2DWNyOiJC0xY3utikS7i8gNXrpKlzIYbmOaP4xrLU='});
        add({async: false, src: '/good.js', crossOrigin: '', integrity: 'sha256-Iw2DWNyOiJC0xY3utikS7i8gNXrpKlzIYbmOaP4xrLU='});
        add({async: false, src: 'data:text/javascript,1'});</script>
        <link rel=stylesheet href=/bare.css>",
    );
    p.end();
    p.run(Duration::from_millis(200));
    let mut out = p.eval("out.sort().join()").unwrap();
    out.truncate(40);
    assert_eq!(out, "came,came,not,not");
    let asked: Vec<_> = asked.borrow().iter().map(|r| r.url.clone()).collect();
    assert!(
        asked.contains(&"https://a.test/good.js".into()),
        "{asked:?}"
    );
    assert!(!asked
        .iter()
        .any(|u| u.contains("bare") || u.contains("closed")));
}
