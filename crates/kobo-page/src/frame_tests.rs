//! Tests of pages inside a page, for what the shared test suite cannot say:
//! which of them are fetched at all, and what is left of one that has gone.

use crate::live::Frames;
use crate::net::{Arrival, Head, Net, Request};
use crate::page::page;
use crate::{LivePage, Options};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

/// Answers every request with the same page, and notes what was asked for.
#[derive(Default)]
struct Answers {
    page: &'static str,
    asked: Rc<RefCell<Vec<String>>>,
    ready: VecDeque<(u64, Arrival)>,
}
impl Net for Answers {
    fn start(&mut self, id: u64, request: Request) {
        self.asked.borrow_mut().push(request.url.clone());
        let head = Head {
            status: 200,
            reason: "OK".into(),
            url: request.url,
            headers: vec![("Content-Type".into(), "text/html".into())],
        };
        let body = self.page.as_bytes().to_vec();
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
/// A page that has loaded, with all its frames, and the addresses it wanted.
fn shown(frames: Frames, body: &str, inner: &'static str) -> (LivePage, Vec<String>) {
    let options = Options {
        frames,
        ..Options::default()
    };
    shown_with(options, body, inner)
}
pub(crate) fn shown_with(
    options: Options,
    body: &str,
    inner: &'static str,
) -> (LivePage, Vec<String>) {
    let asked = Rc::default();
    let net = Answers {
        page: inner,
        asked: Rc::clone(&asked),
        ..Answers::default()
    };
    let mut p = LivePage::new("https://example.com/", options, Box::new(net));
    p.read(&format!("<!doctype html><body>{body}"));
    p.end();
    for _ in 0..20 {
        p.run(Duration::from_millis(50));
    }
    let asked = asked.borrow().clone();
    (p, asked)
}
fn ask(p: &mut LivePage, script: &str) -> String {
    p.eval(script).unwrap_or_else(|e| format!("{e:?}"))
}

const TWO: &str = "<iframe id=a src=/near></iframe><iframe id=b src=https://ads.example/></iframe>";
const INNER: &str = "<p id=here>inside</p><script>parent.postMessage(origin, '*')</script>";

#[test]
fn a_page_of_the_same_site_runs_its_scripts_in_a_window_of_its_own() {
    let (mut p, asked) = shown(Frames::SameOrigin, TWO, INNER);
    assert_eq!(asked, ["https://example.com/near"]);
    let script = "[a.contentDocument.getElementById('here').textContent,
        a.contentWindow.Array === Array, a.contentWindow.parent === window,
        a.contentWindow.frameElement === a, frames.length].join(' ')";
    assert_eq!(ask(&mut p, script), "inside false true true 2");
}

#[test]
fn a_frame_from_elsewhere_is_empty_unless_all_are_wanted() {
    let (mut p, _) = shown(Frames::SameOrigin, TWO, INNER);
    assert_eq!(ask(&mut p, "String(b.contentDocument)"), "null");
    let (_, asked) = shown(Frames::All, TWO, INNER);
    assert_eq!(asked, ["https://example.com/near", "https://ads.example/"]);
}

fn seen(body: &str) -> (LivePage, Vec<String>) {
    let options = Options {
        frames: Frames::Seen,
        book: Some(Rc::new(kobo_paint::FontBook::new())),
        ..Options::default()
    };
    shown_with(options, body, INNER)
}

#[test]
fn a_frame_from_elsewhere_is_fetched_once_the_page_has_loaded_if_it_is_to_be_seen() {
    let body = "<script>var when = []; onload = () => when.push('page');
            onmessage = e => when.push(e.data)</script>
        <iframe src=https://chart.example/ width=300 height=200></iframe>
        <iframe src=https://count.example/ width=1 height=1></iframe>
        <iframe src=https://count.example/ style='width:0;height:0;border:0'></iframe>
        <iframe src=https://count.example/ hidden></iframe>
        <div style='display:none'><iframe src=https://ask.example/></iframe></div>";
    let (mut p, asked) = seen(body);
    assert_eq!(asked, ["https://ask.example/", "https://chart.example/"]);
    assert_eq!(
        ask(&mut p, "when.join(' ')"),
        "page https://ask.example https://chart.example"
    );
}

#[test]
fn a_frame_from_elsewhere_that_lies_far_down_waits_and_there_are_only_a_few() {
    let far = "<div style='height:90000px'></div><iframe src=https://far.example/></iframe>";
    assert!(seen(far).1.is_empty());
    let many = "<iframe src=https://a.example/></iframe>".repeat(9);
    assert_eq!(seen(&many).1.len(), 6);
}

#[test]
fn without_frames_nothing_is_fetched_and_every_frame_tells_that_it_has_loaded() {
    let body = "<script>var told = 0</script>
        <iframe id=a src=/near onload='told++'></iframe>
        <iframe id=c srcdoc='<p>text</p>' onload='told++'></iframe>";
    let (mut p, asked) = shown(Frames::None, body, INNER);
    assert!(asked.is_empty());
    let script = "[told, document.readyState, a.contentDocument.body.childNodes.length,
        c.contentDocument.body.childNodes.length].join(' ')";
    assert_eq!(ask(&mut p, script), "2 complete 0 0");
}

#[test]
fn a_page_of_another_site_shows_nothing_of_itself() {
    let (mut p, _) = shown(Frames::All, TWO, INNER);
    let script = "(() => {
        const out = [b.contentWindow.length, b.contentWindow.closed];
        for (const f of [w => w.document, w => w.here, w => w.location.hash, w => w.x = 1]) {
            try { f(b.contentWindow); out.push('seen'); } catch (e) { out.push(e.name); }
        }
        return out.join(' ');
    })()";
    assert_eq!(
        ask(&mut p, script),
        "0 false SecurityError SecurityError SecurityError SecurityError"
    );
}

#[test]
fn a_sandboxed_page_can_neither_run_scripts_nor_send_the_page_elsewhere() {
    let body = "<script>var heard = []; onmessage = e => heard.push(e.data)</script>
        <iframe sandbox srcdoc=\"<script>parent.postMessage('still', '*')</script>\"></iframe>
        <iframe sandbox=allow-scripts srcdoc=\"<script>
            try { top.location = 'https://ads.example/' }
            catch (e) { parent.postMessage(origin + ' ' + e.name, '*') }</script>\"></iframe>";
    let (mut p, _) = shown(Frames::All, body, INNER);
    assert_eq!(ask(&mut p, "heard.join()"), "null SecurityError");
    let asks = p.asks();
    assert!(!format!("{asks:?}").contains("ads.example"));
}

#[test]
fn the_windows_of_frames_that_are_gone_are_given_back() {
    let (mut p, _) = shown(Frames::All, "<div id=box></div>", INNER);
    let script = "for (let i = 0; i < 30; i++) {
        box.innerHTML = '<iframe></iframe>';
        box.firstChild.contentWindow.big = new Array(1000).fill(i);
    }
    box.innerHTML = ''";
    ask(&mut p, script);
    p.run(Duration::from_millis(50));
    p.vm.collect_garbage();
    p.vm.collect_garbage();
    let left = page(&mut p.vm).windows.iter().flatten().count();
    // The page's own share is in use, and so not among those put aside.
    assert!(left <= 1, "{left} windows are left");
}

/// A page whose scripts may open windows, after it ran one.
fn opening(script: &str) -> LivePage {
    let options = Options {
        frames: Frames::All,
        popups: true,
        ..Options::default()
    };
    let body = "<input id=field><iframe id=a src=/near></iframe><button id=last></button>";
    let (mut p, _) = shown_with(options, body, "<p>inside</p><input id=inner>");
    ask(&mut p, script);
    settle(&mut p);
    p
}
fn settle(p: &mut LivePage) {
    for _ in 0..10 {
        p.run(Duration::from_millis(50));
    }
}
fn tab(p: &mut LivePage) {
    let key = crate::ui::Key::named("Tab");
    p.act(|vm| crate::ui::key_down(vm, &key, false).map(|_| ()));
}

#[test]
fn without_windows_of_its_own_the_program_is_asked_to_go_there() {
    let (mut p, _) = shown(Frames::All, "", INNER);
    assert_eq!(ask(&mut p, "String(open('/other'))"), "null");
    assert!(format!("{:?}", p.asks()).contains("https://example.com/other"));
}

#[test]
fn an_empty_window_that_a_form_opens_hears_of_the_page_what_the_page_lets_it() {
    let mut p = opening(
        "document.body.insertAdjacentHTML('beforeend',
            '<form id=f action=about:blank target=more></form>'); f.submit()",
    );
    let said = "open('', f.target).document.referrer";
    assert_eq!(ask(&mut p, said), "https://example.com/");
    let quiet = "document.head.insertAdjacentHTML('beforeend',
        '<meta name=referrer content=no-referrer>'); f.target = 'quiet'; f.submit()";
    ask(&mut p, quiet);
    settle(&mut p);
    assert_eq!(ask(&mut p, said), "");
}

#[test]
fn an_opened_window_reaches_its_opener_until_it_is_closed() {
    let mut p = opening("w = open('/other', 'more', 'width=300,height=200')");
    let script = "[w.opener === window, w.top === w, w.name, w.document.body.innerText.trim(),
        w.locationbar.visible, open('', 'more') === w, w.closed].join(' ')";
    assert_eq!(
        ask(&mut p, script),
        "true true more inside false true false"
    );
    // The program shows the page still, and knows of nothing else.
    assert!(!format!("{:?}", p.asks()).contains("other"));
    ask(&mut p, "w.close()");
    settle(&mut p);
    assert_eq!(
        ask(&mut p, "[w.closed, w.opener, length].join()"),
        "true,,1"
    );
}

#[test]
fn a_page_that_asks_for_no_opener_gets_no_window() {
    let mut p = opening("w = open('/other', '', 'noopener')");
    assert_eq!(ask(&mut p, "String(w)"), "null");
}

#[test]
fn no_window_opens_while_a_page_is_being_left() {
    let mut p = opening(
        "a.contentWindow.onpagehide = () => tried = String(open('/late'));
        a.contentWindow.onbeforeunload = () => asked = String(open('/late'));
        a.src = '/next'",
    );
    assert_eq!(ask(&mut p, "[asked, tried].join()"), "null,null");
}

#[test]
fn a_document_is_not_begun_anew_while_its_page_is_being_left() {
    let mut p = opening(
        "a.contentWindow.onpagehide = () => {
            const d = a.contentDocument;
            left = [d.open() === d, d.write('x'), d.body.innerText.trim()].join();
        };
        a.src = '/next'",
    );
    assert_eq!(ask(&mut p, "left"), "true,,inside");
}

#[test]
fn a_touch_in_one_window_does_not_count_in_another() {
    let mut p = opening("w = open('/other')");
    tab(&mut p);
    let touched = "[w, window, a.contentWindow].map(x => x.navigator.userActivation.isActive)";
    assert_eq!(
        ask(&mut p, &format!("{touched}.join()")),
        "true,false,false"
    );
}

#[test]
fn tab_goes_into_a_frame_and_out_at_its_other_end() {
    let mut p = opening("heard = []; a.contentWindow.onblur = () => heard.push('out')");
    let place = "document.activeElement.id + ' ' + a.contentDocument.activeElement.id";
    let mut seen = Vec::new();
    for _ in 0..3 {
        tab(&mut p);
        seen.push(ask(&mut p, place));
    }
    assert_eq!(seen, ["field ", "a inner", "last "]);
    assert_eq!(ask(&mut p, "heard.join()"), "out");
}

#[test]
fn a_page_is_not_shown_in_itself() {
    let (mut p, asked) = shown(Frames::All, "<iframe id=a src='/#again'></iframe>", INNER);
    assert_eq!(asked, Vec::<String>::new());
    assert_eq!(ask(&mut p, "a.contentDocument.URL"), "about:blank");
}

const OPENS: &str = "<p>Shop</p><button id=b>Sign in with the other site</button><script>
    var said = []; addEventListener('message', e => said.push(e.origin + ' ' + e.data));
    b.onclick = () => { w = open('https://login.example/ask', 'login', 'width=300,height=300') }
    </script>";
const ASKS: &str =
    "<title>Sign in</title><p id=ask>Who are you?</p><button id=yes>It is me</button>
    <script>yes.onclick = () => { opener.postMessage('it is them', '*'); close() }</script>";

#[test]
fn a_window_that_the_reader_opens_lies_over_the_page_until_it_closes_itself() {
    let options = Options {
        popups: true,
        shows_windows: true,
        fonts: Some(Rc::new(kobo_flow::Average)),
        ..Options::default()
    };
    let (mut p, _) = shown_with(options, OPENS, ASKS);
    // A page that opens one by itself gets none.
    assert_eq!(ask(&mut p, "String(open('https://ads.example/'))"), "null");
    assert!(p.window().is_none());
    let doc = p.page().doc();
    let b = p.page().dom.by_id(doc, &"b".into()).expect("a button");
    p.tap(b.raw());
    p.run(Duration::from_millis(200));
    let (address, title) = p.window().expect("a window");
    assert_eq!(
        (&*address, &*title),
        ("https://login.example/ask", "Sign in")
    );
    let front = crate::frame::popup::front_doc(p.page());
    let yes = p.page().dom.by_id(front, &"yes".into()).expect("a button");
    p.tap(yes.raw());
    p.run(Duration::from_millis(200));
    assert!(p.window().is_none());
    assert_eq!(
        ask(&mut p, "said.join()"),
        "https://login.example it is them"
    );
    // The reader may close one as well.
    p.tap(b.raw());
    p.run(Duration::from_millis(200));
    assert!(p.close_window());
    p.run(Duration::from_millis(200));
    assert_eq!(ask(&mut p, "String(w.closed)"), "true");
}

#[test]
fn a_function_taken_from_another_window_works_on_what_it_is_used_on() {
    // Pages do so for a function that nobody has put another in the place of,
    // and go on using it when the frame is gone.
    let (mut p, _) = shown(Frames::All, "<p>One</p>", INNER);
    let script = "(() => {
        const f = document.createElement('iframe');
        document.body.append(f);
        const w = f.contentWindow, out = [];
        const get = (of, name) => Object.getOwnPropertyDescriptor(of, name).get;
        const { replaceState, pushState } = w.History.prototype;
        replaceState.call(history, { a: 1 }, '', '?one');
        out.push(location.search, get(w.History.prototype, 'state').call(history).a);
        out.push(w.location.href, String(w.history.state));
        out.push(get(w.location, 'search').call(location));
        w.performance.mark.call(performance, 'here');
        out.push(performance.getEntriesByName('here').length);
        out.push(w.performance.getEntriesByName('here').length);
        const e = w.document.createEvent.call(document, 'Event');
        out.push(e instanceof Event);
        f.remove();
        pushState.call(history, null, '', '?two');
        out.push(location.search, history.length);
        return out.join(' ');
    })()";
    assert_eq!(
        ask(&mut p, script),
        "?one 1 about:blank null ?one 1 0 true ?two 2"
    );
}
/// The function is of the page's own window and works in the window that its
/// object is of. That must not open a window of another site.
#[test]
fn a_borrowed_function_tells_nothing_of_a_page_of_another_site() {
    let (mut p, _) = shown(Frames::All, TWO, "<title>Secret</title>");
    let script = "(() => {
        const own = document.querySelector('#a').contentWindow;
        const other = document.querySelector('#b').contentWindow;
        const get = (of, name) => Object.getOwnPropertyDescriptor(of, name).get;
        const all = {
            href: w => get(location, 'href').call(w.location),
            search: w => get(location, 'search').call(w.location),
            text: w => location.toString.call(w.location),
            reload: w => location.reload.call(w.location),
            state: w => get(History.prototype, 'state').call(w.history),
            push: w => history.pushState.call(w.history, 1, ''),
            cookie: w => get(Document.prototype, 'cookie').call(w.document),
            marks: w => performance.getEntries.call(w.performance),
        };
        const said = w => Object.keys(all).filter(k => {
            try { all[k](w); return true; } catch { return false; }
        });
        return said(other).join() + ' | ' + said(own).length;
    })()";
    assert_eq!(ask(&mut p, script), " | 8");
}

#[test]
fn a_frame_in_a_sandboxed_page_is_in_its_sandbox_too() {
    let body = "<script>var heard = []; onmessage = e => heard.push(e.data)</script>
        <iframe sandbox=allow-scripts srcdoc=\"<iframe src=/near></iframe>\"></iframe>";
    let inner = "<script>top.postMessage(origin, '*')</script>";
    let (mut p, _) = shown(Frames::All, body, inner);
    assert_eq!(ask(&mut p, "heard.join()"), "null");
}

#[test]
fn an_empty_frame_knows_the_page_around_it_and_does_not_speak_for_it() {
    let (mut p, _) = shown(Frames::All, "<iframe id=a></iframe>", "");
    let script = "a.contentDocument.referrer";
    assert_eq!(ask(&mut p, script), "https://example.com/");
    let page = p.page();
    let doc = crate::frame::documents(page).next().expect("one frame");
    assert_eq!(crate::windows::spoken_of(page, doc), "");
    assert_eq!(
        crate::windows::address_of(page, doc),
        "https://example.com/"
    );
}
