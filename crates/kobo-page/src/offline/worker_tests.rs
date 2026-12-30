//! What service workers may do, and what is kept from them.

use super::tests::{heard, Disk, File, World};
use crate::LivePage;

const SITE: &str = "https://example.com/";
const JS: &str = "200\ncontent-type: text/javascript";
const HTML: &str = "200\ncontent-type: text/html";
const TEXT: &str = "200\ncontent-type: text/plain";
/// Registers a worker for all of the site and waits until it serves the page.
const SERVED: &str = "const w = navigator.serviceWorker;
    const served = new Promise(y => w.oncontrollerchange = y);
    await w.register('/w.js'); await served;";
/// What a worker needs so that the page which has registered it is served.
const CLAIMS: &str = "onactivate = e => e.waitUntil(clients.claim());";

fn leaked(s: String) -> &'static str {
    s.leak()
}
/// A page that is served by this worker, with a few more files on the web.
fn served(worker: &str, files: &[File]) -> (World, LivePage) {
    let worker = leaked(format!("{CLAIMS}{worker}"));
    let mut all = vec![("https://example.com/w.js", JS, worker)];
    all.extend(files);
    let w = World::new(&all);
    let mut p = w.open(SITE);
    assert_eq!(heard(&mut p, SERVED), "");
    w.urls();
    (w, p)
}
/// What was asked for since the last time, but for the script of the worker,
/// which is looked for again after each page of a frame.
fn asked_beside_the_worker(w: &World) -> Vec<String> {
    let mut urls = w.urls();
    urls.retain(|u| !u.ends_with("/w.js"));
    urls
}
/// The value of a header of the last request to an address.
fn said(w: &World, url: &str, name: &str) -> Option<String> {
    let asked = w.asked.borrow();
    let r = asked.iter().rev().find(|r| r.url == url)?;
    let mut all = r.headers.iter();
    all.find(|h| h.0.eq_ignore_ascii_case(name))
        .map(|h| h.1.clone())
}

#[test]
fn a_worker_has_to_come_from_its_own_site_as_a_script_and_stays_in_its_folder() {
    let files = [
        ("https://example.com/w.js", JS, ""),
        ("https://example.com/in/w.js", JS, ""),
        (
            "https://example.com/in/wide.js",
            "200\ncontent-type: text/javascript\nservice-worker-allowed: /",
            "",
        ),
        ("https://example.com/text.js", TEXT, ""),
        (
            "https://example.com/none.js",
            "404\ncontent-type: text/javascript",
            "",
        ),
        ("https://example.com/moved.js", "302\nlocation: /w.js", ""),
        ("https://example.org/w.js", JS, ""),
    ];
    let w = World::new(&files);
    let mut p = w.open(SITE);
    let script = "const w = navigator.serviceWorker;
        const at = async (...x) => {
            try { say((await w.register(...x)).scope); } catch (e) { say(e.name); } };
        await at('/in/w.js');
        await at('/in/w.js', {scope: '/'});
        await at('/in/wide.js', {scope: '/'});
        await at('/text.js'); await at('/none.js'); await at('/moved.js');
        await at('https://example.org/w.js');
        await at('/w.js', {scope: 'https://example.org/'});
        await at('data:text/javascript,1'); await at('/a%2fw.js');";
    let refused = "SecurityError";
    let want = format!(
        "https://example.com/in/; {refused}; https://example.com/; {refused}; TypeError; \
         {refused}; {refused}; {refused}; TypeError; TypeError"
    );
    assert_eq!(heard(&mut p, script), want);
    assert_eq!(
        said(&w, "https://example.com/in/w.js", "service-worker").as_deref(),
        Some("script")
    );
    // Nobody went where the redirect leads, nor to the other site.
    let urls = w.urls();
    assert!(!urls.iter().any(|u| u == "https://example.com/w.js"));
    assert!(!urls.iter().any(|u| u.starts_with("https://example.org")));
}
#[test]
fn only_a_safe_page_in_safe_company_finds_service_workers() {
    let look = "say(typeof navigator.serviceWorker, typeof ServiceWorker)";
    let none = "undefined undefined";
    for (url, want) in [
        ("http://example.com/", none),
        ("http://localhost/", "object function"),
        (SITE, "object function"),
    ] {
        let mut p = World::default().open(url);
        assert_eq!(heard(&mut p, look), want, "{url}");
    }
    // A safe frame in a page that anybody can have changed.
    let frame = "<script>parent.postMessage(typeof navigator.serviceWorker, '*')</script>";
    let w = World::new(&[("https://example.org/f", HTML, frame)]);
    let html = "<iframe src='https://example.org/f'></iframe>
        <script>onmessage = e => window.got = e.data</script>";
    let mut p = w.open_with("http://example.com/", html, Vec::new());
    assert_eq!(p.eval("window.got").as_deref(), Ok("undefined"));
    let mut p = w.open_with(SITE, html, Vec::new());
    assert_eq!(p.eval("window.got").as_deref(), Ok("object"));
}
#[test]
fn the_page_says_where_its_service_workers_may_come_from() {
    let w = World::new(&[("https://example.com/w.js", JS, "")]);
    let policy = |s: &str| vec![("content-security-policy".to_string(), s.to_string())];
    let script = "say(await name(() => navigator.serviceWorker.register('/w.js')))";
    for (rules, want) in [
        ("worker-src 'none'", "SecurityError"),
        ("worker-src https://example.org", "SecurityError"),
        ("worker-src 'self'", "fine"),
    ] {
        let mut p = w.open_with(SITE, "", policy(rules));
        w.urls();
        assert_eq!(heard(&mut p, script), want, "{rules}");
        assert_eq!(w.urls().is_empty(), want != "fine", "{rules}");
    }
}
#[test]
fn a_frame_without_an_origin_gets_no_service_worker() {
    let w = World::new(&[("https://example.com/w.js", JS, "")]);
    let frame = "<iframe sandbox='allow-scripts' srcdoc=\"<script>
        try { navigator.serviceWorker.register('/w.js'); }
        catch (e) { parent.postMessage(e.name, '*'); }</script>\"></iframe>
        <script>onmessage = e => window.got = e.data</script>";
    let mut p = w.open_with(SITE, frame, Vec::new());
    assert_eq!(p.eval("window.got").as_deref(), Ok("SecurityError"));
    assert!(w.urls().is_empty());
}
#[test]
fn a_frame_of_another_site_has_service_workers_of_its_own() {
    let look = "<script>navigator.serviceWorker.getRegistrations()
        .then(r => parent.postMessage(r.length + ' ' + navigator.serviceWorker.controller, '*'))
        </script>";
    let mut w = World::new(&[
        (
            "https://example.org/w.js",
            JS,
            "onfetch = e => e.respondWith(new Response('no'))",
        ),
        ("https://example.org/f", HTML, look),
    ]);
    w.disk = Some(Disk::default());
    let mut p = w.open("https://example.org/");
    let script = "await navigator.serviceWorker.register('/w.js');
        await navigator.serviceWorker.ready; say('there')";
    assert_eq!(heard(&mut p, script), "there");
    let frame = "<iframe src='https://example.org/f'></iframe>
        <script>onmessage = e => window.got = e.data</script>";
    let mut p = w.open_with(SITE, frame, Vec::new());
    assert_eq!(p.eval("window.got").as_deref(), Ok("0 null"));
    // It is there for the site itself.
    let mut p = w.open("https://example.org/");
    let script = "say((await navigator.serviceWorker.getRegistrations()).length,
        !!navigator.serviceWorker.controller)";
    assert_eq!(heard(&mut p, script), "1 true");
}
#[test]
fn a_hidden_answer_stands_for_nothing_that_can_be_read() {
    let worker = "onfetch = e => { const u = new URL(e.request.url);
        if (u.pathname == '/hidden')
            e.respondWith(fetch('https://example.org/x', {mode: 'no-cors'})); }";
    let theirs = ("https://example.org/x", TEXT, "their text");
    let (_, mut p) = served(worker, &[theirs]);
    let script = "for (const mode of ['no-cors', 'cors', 'same-origin'])
            try { const r = await fetch('/hidden', {mode});
                say(r.type, r.status, r.url, [...r.headers].length, (await r.text()).length);
            } catch (e) { say(mode, e.name); }";
    let want = "opaque 0  0 0; cors TypeError; same-origin TypeError";
    assert_eq!(heard(&mut p, script), want);
}
#[test]
fn a_hidden_part_does_not_stand_for_the_whole() {
    let worker = "onfetch = e => { const u = new URL(e.request.url);
        if (u.pathname == '/part') e.respondWith(fetch('https://example.org/x',
            {mode: 'no-cors', headers: {range: 'bytes=1-2'}})); }";
    let part = (
        "https://example.org/x",
        "206\ncontent-range: bytes 1-2/9",
        "ar",
    );
    let (_, mut p) = served(worker, &[part]);
    let script = "say(await name(() => fetch('/part', {mode: 'no-cors'})));
        say(await name(() => fetch('/part', {mode: 'no-cors', headers: {range: 'bytes=1-2'}})))";
    // Without leave no page can ask for a part in that mode either.
    assert_eq!(heard(&mut p, script), "TypeError; TypeError");
}
#[test]
fn whoever_does_not_go_on_is_told_that_an_answer_was_sent_on() {
    let worker = "onfetch = e => { const u = new URL(e.request.url);
        if (u.pathname == '/on') e.respondWith(fetch('/from'));
        if (u.pathname == '/stop') e.respondWith(fetch('/from', {redirect: 'manual'})); }";
    let files = [
        ("https://example.com/from", "302\nlocation: /to", ""),
        ("https://example.com/to", TEXT, "there"),
    ];
    let (_, mut p) = served(worker, &files);
    let script = "for (const redirect of ['follow', 'error', 'manual'])
            for (const u of ['/on', '/stop'])
                try { const r = await fetch(u, {redirect}); say(r.type, r.redirected, r.url);
                } catch (e) { say(e.name); }";
    let there = "basic true https://example.com/to";
    let want = format!(
        "{there}; TypeError; TypeError; TypeError; TypeError; \
         opaqueredirect false https://example.com/from"
    );
    assert_eq!(heard(&mut p, script), want);
}
#[test]
fn what_a_worker_makes_up_is_held_against_the_sum_that_the_page_names() {
    let worker = "onfetch = e => { const u = new URL(e.request.url);
        if (u.pathname == '/made.js')
            e.respondWith(new Response('ran = 1', {headers: {'content-type': 'text/javascript'}}))
    }";
    let (_, mut p) = served(worker, &[]);
    let script = "const digest = async t => 'sha256-' + btoa(String.fromCharCode(
            ...new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(t)))));
        for (const of of ['ran = 1', 'ran = 2']) {
            window.ran = 0;
            const s = document.createElement('script');
            [s.src, s.integrity] = ['/made.js', await digest(of)];
            await new Promise(y => { s.onload = s.onerror = y; document.head.append(s); });
            say(ran, await name(() => fetch('/made.js', {integrity: s.integrity})));
        }";
    assert_eq!(heard(&mut p, script), "1 fine; 0 TypeError");
}
#[test]
fn a_page_that_may_not_ask_does_not_get_as_far_as_its_worker() {
    let worker = leaked(format!(
        "{CLAIMS} seen = []; onfetch = e => {{ seen.push(e.request.url);
            e.respondWith(new Response('made')); }};
        onmessage = e => e.source.postMessage(seen.join())"
    ));
    let w = World::new(&[("https://example.com/w.js", JS, worker)]);
    let rules = "connect-src https://example.com; img-src https://example.com";
    let rules = vec![("content-security-policy".into(), rules.into())];
    let mut p = w.open_with(SITE, "", rules);
    assert_eq!(heard(&mut p, SERVED), "");
    let script = "say(await name(() => fetch('https://example.org/x')));
        const i = new Image; i.src = 'https://example.org/i';
        await new Promise(y => i.onerror = i.onload = y);
        say(await name(() => fetch('/own')));
        const w = navigator.serviceWorker, heard = new Promise(y => w.onmessage = y);
        w.controller.postMessage(1); say((await heard).data);";
    let want = "TypeError; fine; https://example.com/own";
    assert_eq!(heard(&mut p, script), want);
}
#[test]
fn a_worker_asks_by_its_own_rules_and_not_by_those_of_the_page() {
    let worker = leaked(format!(
        "{CLAIMS} onfetch = e => e.respondWith(fetch('https://example.org/x', {{mode: 'no-cors'}})
            .then(() => new Response('had it'), e => new Response(e.name)))"
    ));
    let head = "200\ncontent-type: text/javascript\ncontent-security-policy: connect-src 'self'";
    let w = World::new(&[
        ("https://example.com/w.js", head, worker),
        ("https://example.org/x", TEXT, "x"),
    ]);
    let mut p = w.open(SITE);
    assert_eq!(heard(&mut p, SERVED), "");
    w.urls();
    let script = "say(await (await fetch('/a')).text())";
    assert_eq!(heard(&mut p, script), "TypeError");
    assert!(w.urls().is_empty());
}
#[test]
fn a_page_that_another_site_leads_to_stays_so_when_the_worker_hands_it_on() {
    let worker = "onfetch = e => {
        if (e.request.url.includes('/page')) e.respondWith(fetch(e.request)); }";
    let page = "https://example.com/page";
    let form = "<form method=post action='https://example.com/page?form'></form>
        <script>onmessage = () => document.forms[0].submit()</script>";
    let go = "<script>onmessage = () => location = 'https://example.com/page?go'</script>";
    let files = [
        (page, HTML, "a page"),
        ("https://example.org/form", HTML, form),
        ("https://example.org/go", HTML, go),
    ];
    let (w, mut p) = served(worker, &files);
    let script =
        "const show = src => new Promise(y => { const f = document.createElement('iframe');
            f.src = src; f.onload = () => y(f); document.body.append(f); });
        await show('/page?own');
        for (const u of ['form', 'go']) {
            const f = await show('https://example.org/' + u);
            const next = new Promise(y => f.onload = y);
            f.contentWindow.postMessage(1, '*'); await next;
        }";
    assert_eq!(heard(&mut p, script), "");
    let asked = w.asked.borrow();
    let find = |url: &str| {
        let r = asked.iter().find(|r| r.url == format!("{page}?{url}"));
        let r = r.expect(url);
        let says = |n: &str| {
            let h = r.headers.iter().find(|h| h.0 == n);
            h.map_or("-", |h| &h.1).to_string()
        };
        (
            r.why().is_crossed(&r.url),
            says("Sec-Fetch-Site"),
            says("Origin"),
        )
    };
    assert_eq!(find("own"), (false, "same-origin".into(), "-".into()));
    assert_eq!(find("go"), (true, "cross-site".into(), "-".into()));
    let from = "https://example.org".to_string();
    assert_eq!(find("form"), (true, "cross-site".into(), from));
}
#[test]
fn a_worker_that_never_answers_fails_the_request_and_not_the_page() {
    let worker = "onfetch = e => { if (e.request.url.endsWith('/never'))
        e.respondWith(new Promise(() => {})); }";
    let (_, mut p) = served(worker, &[("https://example.com/a", TEXT, "a")]);
    let script = "const other = fetch('/a').then(r => r.text());
        say(await name(() => fetch('/never'))); say(await other)";
    assert_eq!(heard(&mut p, script), "TypeError; a");
}
#[test]
fn nobody_keeps_a_worker_alive_for_ever() {
    // Each message has it wait for another that it sends to itself.
    let worker = "onmessage = e => { e.waitUntil(new Promise(() => {}));
        self.serviceWorker.postMessage(1); }";
    let (_, mut p) = served(worker, &[]);
    let script = "navigator.serviceWorker.controller.postMessage(1);
        await new Promise(y => setTimeout(y, 100)); say('sent')";
    assert_eq!(heard(&mut p, script), "sent");
    p.run(std::time::Duration::from_secs(8));
    let running = super::registry::known(crate::page::page(&mut p.vm)).unwrap();
    assert!(running.running.is_empty(), "it still runs");
}
#[test]
fn a_worker_that_does_not_listen_is_not_sent_messages_without_end() {
    let (_, mut p) = served("onmessage = () => {}", &[]);
    let script = "const c = navigator.serviceWorker.controller;
        for (let i = 0; i < 5000; i++) c.postMessage(i); say('sent')";
    p.eval(&format!("log = []; (async () => {{ {script} }})()"))
        .unwrap();
    let all = &super::registry::known(crate::page::page(&mut p.vm))
        .unwrap()
        .events;
    assert!(all.len() <= 1000, "{} wait", all.len());
}
#[test]
fn what_one_sites_worker_makes_is_not_shown_in_the_frames_of_another() {
    let sheet = "https://example.org/s.css";
    let frame = "<link rel=stylesheet href=/s.css><p>text
        <script>onload = () => parent.postMessage(getComputedStyle(
            document.querySelector('p')).color, '*')</script>";
    let worker = "onfetch = e => { if (e.request.url.endsWith('.css'))
        e.respondWith(new Response('p { color: red }',
            {headers: {'content-type': 'text/css', 'access-control-allow-origin': '*'}})); }";
    let files = [
        (sheet, "200\ncontent-type: text/css", "p { color: blue }"),
        ("https://example.org/f", HTML, frame),
    ];
    let (_, mut p) = served(worker, &files);
    let script = "const l = document.createElement('link');
        [l.rel, l.as, l.href] = ['preload', 'style', 'https://example.org/s.css'];
        await new Promise(y => { l.onload = l.onerror = y; document.head.append(l); });
        const f = document.createElement('iframe'); f.src = 'https://example.org/f';
        const heard = new Promise(y => onmessage = y); document.body.append(f);
        say((await heard).data)";
    assert_eq!(heard(&mut p, script), "rgb(0, 0, 255)");
}
#[test]
fn a_canvas_is_open_only_if_no_answer_for_the_picture_was_hidden() {
    let dot = "R0lGODlhAQABAIAAAP///wAAACwAAAAAAQABAAACAkQBADs=";
    let worker = leaked(format!(
        "let n = 0; onfetch = e => {{ const u = new URL(e.request.url);
            if (!u.pathname.startsWith('/i')) return;
            const own = () => new Response(Uint8Array.from(atob('{dot}'), c => c.charCodeAt(0)),
                {{headers: {{'content-type': 'image/gif', 'access-control-allow-origin': '*'}}}});
            if (u.search == '?made' || u.search == '?both' && n++) e.respondWith(own()); }}"
    ));
    // The file is no picture, which is all the same for who may look at it.
    let theirs = (
        "https://example.org/i",
        "200\ncontent-type: image/gif",
        "GIF89a\u{1}\0\u{1}\0\0\0\0\0\0",
    );
    let (_, mut p) = served(worker, &[theirs]);
    let script = "const show = (u, how) => new Promise(y => { const i = new Image;
            if (how) i.crossOrigin = how;
            i.onload = i.onerror = () => y(i); i.src = 'https://example.org/i' + u; });
        const open = i => { const c = document.createElement('canvas').getContext('2d');
            c.drawImage(i, 0, 0);
            try { c.getImageData(0, 0, 1, 1); return 'open' } catch (e) { return e.name } };
        const made = await show('?made'); say(open(made), made.currentSrc);
        say(open(await show('?theirs')));
        say(open(await show('?both')), open(await show('?both', 'anonymous')));";
    let closed = "SecurityError";
    let want = format!("open https://example.org/i?made; {closed}; {closed} {closed}");
    assert_eq!(heard(&mut p, script), want);
}
#[test]
fn a_page_that_is_sent_nowhere_is_shown_as_it_is() {
    let worker = "onfetch = e => { if (e.request.url.endsWith('/page'))
        e.respondWith(fetch(new Request(e.request.url, {redirect: 'manual'}))); }";
    let page = (
        "https://example.com/page",
        "302\ncontent-type: text/html",
        "<p>still here",
    );
    let (_, mut p) = served(worker, &[page]);
    let script = "const f = document.createElement('iframe'); f.src = '/page';
        await new Promise(y => { f.onload = y; document.body.append(f); });
        say(f.contentDocument.body.textContent)";
    assert_eq!(heard(&mut p, script), "still here");
}
#[test]
fn each_address_on_the_way_to_a_page_is_for_the_worker_that_has_it() {
    let worker = "onfetch = e => { const u = new URL(e.request.url);
        if (u.pathname == '/a') e.respondWith(Response.redirect('/b'));
        if (u.pathname == '/c') e.respondWith(new Response('c of ' + u.hash,
            {headers: {'content-type': 'text/html'}})); }";
    let b = ("https://example.com/b", "302\nlocation: /c", "");
    let (w, mut p) = served(worker, &[b]);
    let script = "const f = document.createElement('iframe'); f.src = '/a#place';
        await new Promise(y => { f.onload = y; document.body.append(f); });
        say(f.contentDocument.body.textContent, f.contentWindow.location.href)";
    let want = "c of #place https://example.com/c#place";
    assert_eq!(heard(&mut p, script), want);
    assert_eq!(asked_beside_the_worker(&w), ["https://example.com/b"]);
}
#[test]
fn a_worker_is_there_for_the_next_page_and_goes_when_it_is_taken_back() {
    let worker = "onfetch = e => { if (e.request.url.endsWith('/made'))
        e.respondWith(new Response(self.word)); }; importScripts('/more.js')";
    let mut w = World::new(&[
        ("https://example.com/w.js", JS, worker),
        ("https://example.com/more.js", JS, "self.word = 'from more'"),
    ]);
    w.disk = Some(Disk::default());
    let mut p = w.open(SITE);
    let script = "const w = navigator.serviceWorker;
        await w.register('/w.js'); await w.ready; say('' + w.controller)";
    assert_eq!(heard(&mut p, script), "null");
    w.urls();
    let mut p = w.open(SITE);
    let script = "const w = navigator.serviceWorker;
        say(w.controller.state, await (await fetch('/made')).text());
        const r = await w.getRegistration();
        say(await r.unregister(), (await w.getRegistrations()).length)";
    assert_eq!(heard(&mut p, script), "activated from more; true 0");
    // It was looked for today, so all of this was there without the network.
    assert!(w.urls().is_empty());
    let mut p = w.open(SITE);
    let script = "say('' + navigator.serviceWorker.controller)";
    assert_eq!(heard(&mut p, script), "null");
    assert!(w.disk.as_ref().unwrap().0.borrow().records.is_empty());
}
#[test]
fn a_new_worker_waits_until_nobody_is_served_by_the_old_one() {
    let (w, mut p) = served("", &[]);
    let mut files = w.files.borrow_mut();
    files[0].2 = "onmessage = () => skipWaiting()";
    drop(files);
    let script = "const w = navigator.serviceWorker, r = await w.getRegistration(), old = r.active;
        const say_when = (s, of) => new Promise(y => s.onstatechange = () => s.state == of && y());
        await r.update(); const next = r.installing; await say_when(next, 'installed');
        say(r.waiting == next, r.active == old, w.controller == old);
        const over = new Promise(y => w.oncontrollerchange = y);
        next.postMessage(1); await over;
        say(w.controller == next, old.state);
        const same = await r.update(); say(same == r, '' + r.installing)";
    assert_eq!(
        heard(&mut p, script),
        "true true true; true redundant; true null"
    );
}
#[test]
fn a_site_can_have_its_pages_fetched_while_the_worker_gets_going() {
    let worker = "onactivate = e => e.waitUntil(registration.navigationPreload.enable()
            .then(() => clients.claim()));
        onfetch = e => { if (e.request.url.endsWith('/page'))
            e.respondWith(e.preloadResponse); }";
    let worker = ("https://example.com/w.js", JS, worker);
    let w = World::new(&[worker, ("https://example.com/page", HTML, "ahead")]);
    let mut p = w.open(SITE);
    assert_eq!(heard(&mut p, SERVED), "");
    let script = "const f = document.createElement('iframe'); f.src = '/page';
        await new Promise(y => { f.onload = y; document.body.append(f); });
        say(f.contentDocument.body.textContent)";
    assert_eq!(heard(&mut p, script), "ahead");
    let page = "https://example.com/page";
    let name = "service-worker-navigation-preload";
    assert_eq!(said(&w, page, name).as_deref(), Some("true"));
    assert_eq!(said(&w, page, "sec-fetch-dest").as_deref(), Some("iframe"));
}
#[test]
fn whoever_waits_for_a_window_that_has_gone_hears_so() {
    let w = World::new(&[("https://example.com/w.js", JS, "")]);
    let mut p = w.open(SITE);
    let script = "onunhandledrejection = e => say('nobody looks after it');
        const f = document.createElement('iframe'); document.body.append(f);
        const w = f.contentWindow.navigator.serviceWorker;
        const wish = w.register('https://example.com/w.js'); w.getRegistrations();
        f.remove(); say(await name(() => wish))";
    assert_eq!(heard(&mut p, script), "InvalidStateError");
}
/// Sets a cookie, and says which it and the page know of.
const COOKIES: &str = "onmessage = e => e.waitUntil((async () => {
        const known = async () => (await cookieStore.getAll()).map(c => c.name + c.value) + '';
        const was = await known();
        const set = await cookieStore.set('b', '2').then(() => 'set', e => e.name);
        e.source.postMessage([was, set, await known(), typeof cookieStore].join('|')); })());";
#[test]
fn a_worker_has_the_cookies_of_its_pages_and_these_hear_of_what_it_changes() {
    let (_w, mut p) = served(COOKIES, &[]);
    let script = "document.cookie = 'a=1';
        cookieStore.onchange = e => say('changed', e.changed.map(c => c.name));
        w.controller.postMessage(0);
        await new Promise(y => w.onmessage = e => y(say(e.data)));
        await new Promise(y => setTimeout(y, 50)); say(document.cookie)";
    let script = format!("const w = navigator.serviceWorker; {script}");
    let said = heard(&mut p, &script);
    assert!(said.contains("a1|set|a1,b2|object"), "{said}");
    assert!(said.contains("changed b"), "{said}");
    assert!(said.ends_with("a=1; b=2"), "{said}");
}
#[test]
fn a_worker_of_a_frame_from_elsewhere_has_no_cookies_as_the_frame_has_none() {
    let worker = leaked(format!("{CLAIMS}{COOKIES}"));
    let frame = "<script>(async () => { const w = navigator.serviceWorker;
            const served = new Promise(y => w.oncontrollerchange = y);
            await w.register('/w.js'); await served;
            w.onmessage = e => parent.postMessage(e.data, '*'); w.controller.postMessage(0);
        })()</script>";
    let w = World::new(&[
        ("https://example.org/w.js", JS, worker),
        ("https://example.org/in", HTML, frame),
    ]);
    let mut p = w.open(SITE);
    let script = "const f = document.createElement('iframe'); f.src = 'https://example.org/in';
        document.body.append(f); say((await new Promise(y => onmessage = y)).data)";
    assert_eq!(heard(&mut p, script), "|SecurityError||object");
}

/// What a frame at an address shows, and how often the worker was asked.
const SHOWN: &str = "const shown = async url => {
        const f = document.createElement('iframe'); f.src = url;
        await new Promise(y => { f.onload = y; document.body.append(f); });
        return f.contentDocument.body.textContent; };
    const read = async (url, how) => (await fetch(url, how)).text();";

#[test]
fn the_rules_of_a_worker_say_which_requests_do_without_it() {
    let worker = "oninstall = e => { e.waitUntil(caches.open('a').then(c =>
            c.put('/kept', new Response('kept', { headers: { 'content-type': 'text/html' } }))));
            e.addRoutes([
                { condition: { urlPattern: '/*.txt', requestMethod: 'get' }, source: 'network' },
                { condition: { urlPattern: new URLPattern({ pathname: '/kept' }) }, source: 'cache' },
                { condition: { or: [{ urlPattern: '/b' }, { not: { requestMode: 'cors' } }] },
                    source: { cacheName: 'none' } }]); };
        onfetch = e => e.respondWith(new Response('worker'));";
    let files = [
        ("https://example.com/a.txt", TEXT, "network"),
        ("https://example.com/b", TEXT, "network b"),
    ];
    let (w, mut p) = served(worker, &files);
    let script = format!(
        "{SHOWN} say(await read('/a.txt'), await read('/a.txt', {{ method: 'POST' }}));
        say(await read('/kept'), await shown('/kept'), await read('/b'), await read('/c'))"
    );
    let want = "network worker; kept kept network b worker";
    assert_eq!(heard(&mut p, &script), want);
    let want = ["https://example.com/a.txt", "https://example.com/b"];
    assert_eq!(asked_beside_the_worker(&w), want);
}
#[test]
fn a_worker_that_does_not_listen_still_has_its_rules_on_the_next_page() {
    let worker = "oninstall = e => { e.waitUntil(caches.open('a').then(c =>
            c.put('/kept', new Response('kept'))));
            e.addRoutes({ condition: { urlPattern: '/kept' }, source: 'cache' }); };";
    let worker = leaked(format!("{CLAIMS}{worker}"));
    let mut w = World::new(&[("https://example.com/w.js", JS, worker)]);
    w.disk = Some(Disk::default());
    let mut p = w.open(SITE);
    let script = format!("{SERVED}{SHOWN} say(await read('/kept'))");
    assert_eq!(heard(&mut p, &script), "kept");
    drop(p);
    let mut p = w.open(SITE);
    let script = format!("{SHOWN} say(await read('/kept'))");
    assert_eq!(heard(&mut p, &script), "kept");
}
#[test]
fn rules_that_say_nothing_or_too_much_are_refused() {
    let worker = "const all = [{ source: 'network' }, { condition: { requestMode: 'cors' } },
            { condition: {}, source: 'network' },
            { condition: { requestMethod: 'connect' }, source: 'network' },
            { condition: { or: [], requestMode: 'cors' }, source: 'network' },
            { condition: { urlPattern: '/a' }, source: 'fetch-event' },
            { condition: { urlPattern: '/(a|b)' }, source: 'network' },
            Array(1025).fill({ condition: { urlPattern: '/a' }, source: 'network' })];
        let said = '', old;
        oninstall = e => { old = e; e.waitUntil((async () => {
            for (const r of all) said += await e.addRoutes(r).then(() => 1, x => x.name[0]);
        })()); };
        addEventListener('activate', e => e.waitUntil((async () => {
            said += ' ' + await old.addRoutes(all[1]).catch(x => x.name);
            await (await caches.open('a')).put('/said', new Response(said));
        })()));";
    // The worker may have ended since, and all that it knew is gone.
    let (_, mut p) = served(worker, &[]);
    let script = "say(await (await caches.match('/said')).text())";
    assert_eq!(heard(&mut p, script), "TTTTTTTT InvalidStateError");
}
#[test]
fn the_network_and_a_worker_can_be_asked_at_once() {
    let worker = "oninstall = e => e.addRoutes({ condition: { urlPattern: '/*' },
            source: 'race-network-and-fetch-handler' });
        onfetch = e => { const u = e.request.url;
            if (u.endsWith('quick')) e.respondWith(new Promise(() => {}));
            if (u.endsWith('none')) e.respondWith(new Response('worker')); };";
    let files = [
        ("https://example.com/quick", TEXT, "network"),
        ("https://example.com/silent", TEXT, "silent"),
    ];
    let (w, mut p) = served(worker, &files);
    let script = format!(
        "{SHOWN} say(await read('/quick'), await read('/none'), await read('/silent'),
            (await fetch('/lost')).status)"
    );
    assert_eq!(heard(&mut p, &script), "network worker silent 404");
    // None of them is sent twice.
    assert_eq!(w.urls().len(), 4);
}

#[test]
fn a_site_can_mend_a_worker_that_breaks_its_pages() {
    let broken =
        "onfetch = e => { if (e.request.mode == 'navigate') e.respondWith(Promise.reject(1)); }";
    let (w, mut p) = served(broken, &[("https://example.com/page", HTML, "page")]);
    let mended = leaked(format!("{CLAIMS} oninstall = () => skipWaiting();"));
    w.files.borrow_mut()[0].2 = mended;
    let script = format!(
        "{SHOWN} const c = navigator.serviceWorker;
        const next = new Promise(y => c.oncontrollerchange = y);
        say(await shown('/page').catch(e => e.name)); await next; say(await shown('/page'))"
    );
    let said = heard(&mut p, &script);
    assert!(said.ends_with("; page"), "{said}");
}
#[test]
fn a_registration_that_ends_has_no_workers_when_they_hear_of_it() {
    let (_, mut p) = served("onmessage = () => {}", &[]);
    let script = "const other = await navigator.serviceWorker.register('/w.js', { scope: '/in/' });
        const last = new Promise(y => { const v = other.installing || other.active;
            v.addEventListener('statechange', () => v.state == 'redundant' && y('' + other.active)); });
        await other.unregister(); say(await last)";
    assert_eq!(heard(&mut p, script), "null");
}

#[test]
fn a_worker_is_told_of_the_cookies_it_has_asked_for() {
    let worker =
        "const say = m => clients.matchAll().then(all => all.forEach(c => c.postMessage(m)));
        const names = l => l.map(c => c.name + '=' + c.value).join('+');
        oncookiechange = e => e.waitUntil(say(e.constructor.name + ' ' + names(e.changed)
            + '/' + names(e.deleted)));";
    let (_, mut p) = served(worker, &[]);
    let script = "const c = navigator.serviceWorker; const { cookies } = await c.ready;
        const got = []; let full;
        c.onmessage = e => { got.push(e.data); if (got.length == 3) full(); };
        const all = new Promise(y => full = y);
        await cookies.subscribe([{ name: 'a' }, { url: '/in/' }, { name: 'a' }]);
        say((await cookies.getSubscriptions()).map(s => s.name + ' ' + s.url).join());
        for (const line of ['other=1', 'a=1; path=/', 'a=1; path=/', 'a=; max-age=0; path=/'])
            document.cookie = line;
        await all; say(got.join());
        await cookies.unsubscribe([{ name: 'a' }]); say((await cookies.getSubscriptions()).length);
        say(await cookies.subscribe([{ url: 'https://example.org/' }]).catch(e => e.name))";
    let event = "ExtendableCookieChangeEvent";
    let want = format!(
        "a https://example.com/,undefined https://example.com/in/; {event} other=1/,\
         {event} a=1/,{event} /a=undefined; 1; TypeError"
    );
    assert_eq!(heard(&mut p, script), want);
}

#[test]
fn a_script_that_is_there_is_only_asked_for_if_it_is_another_one() {
    let head = "200\ncontent-type: text/javascript\netag: \"one\"";
    let w = World::new(&[("https://example.com/w.js", head, "onmessage = () => {}")]);
    let mut p = w.open(SITE);
    let script = "const r = await navigator.serviceWorker.register('/w.js');
        await navigator.serviceWorker.ready; say('' + r.waiting)";
    assert_eq!(heard(&mut p, script), "null");
    let old = said(&w, "https://example.com/w.js", "if-none-match");
    assert_eq!(old, None);
    w.files.borrow_mut()[0] = ("https://example.com/w.js", "304", "");
    let script = "const r = await navigator.serviceWorker.getRegistration();
        await r.update(); say(r.installing, r.waiting, r.active.state)";
    assert_eq!(heard(&mut p, script), "  activated");
    let now = said(&w, "https://example.com/w.js", "if-none-match");
    assert_eq!(now.as_deref(), Some("\"one\""));
}
#[test]
fn a_site_that_clears_what_it_keeps_ends_its_workers_at_once() {
    let worker = "onfetch = e => {
        if (e.request.url.endsWith('/never')) e.respondWith(new Promise(() => {})); };";
    let clears = "200\nclear-site-data: \"storage\"";
    let files = [
        ("https://example.com/clear", clears, ""),
        (
            "https://example.com/slow.js",
            JS,
            "oninstall = e => e.waitUntil(new Promise(() => {}));",
        ),
    ];
    let (_, mut p) = served(worker, &files);
    let script = "const w = navigator.serviceWorker, old = w.controller;
        const over = v => new Promise(y => v.onstatechange = () => y(v.state));
        const slow = (await w.register('/slow.js', {scope: '/slow/'})).installing;
        const moved = new Promise(y => w.oncontrollerchange = () => y('moved'));
        const all = [name(() => fetch('/never')), moved, over(old), over(slow)];
        await fetch('/clear');
        say((await w.getRegistrations()).length);
        say(await Promise.all(all), String(w.controller));
        say(await name(() => w.register('/w.js')));";
    let want = "0; TypeError,moved,redundant,redundant null; fine";
    assert_eq!(heard(&mut p, script), want);
}
