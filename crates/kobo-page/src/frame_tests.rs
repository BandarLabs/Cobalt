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
    /// What every answer says besides its type.
    says: &'static [(&'static str, &'static str)],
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
            headers: [("Content-Type", "text/html")]
                .iter()
                .chain(self.says)
                .map(|h| (h.0.into(), h.1.into()))
                .collect(),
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
    fn can_wait(&self) -> bool {
        true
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
    shown_saying(options, body, inner, &[])
}
fn shown_saying(
    options: Options,
    body: &str,
    inner: &'static str,
    says: &'static [(&'static str, &'static str)],
) -> (LivePage, Vec<String>) {
    let asked = Rc::default();
    let net = Answers {
        page: inner,
        says,
        asked: Rc::clone(&asked),
        ..Answers::default()
    };
    let mut p = LivePage::new("https://example.com/", options, Box::new(net));
    p.read(&format!("<!doctype html><body>{body}"));
    p.end();
    p.pass(Duration::from_secs(1));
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
fn a_collapsed_frame_from_elsewhere_loads_once_when_it_gets_room() {
    for (attr, expand) in [
        ("hidden", "f.removeAttribute('hidden')"),
        ("width=1", "f.setAttribute('width','300')"),
        ("style='height:0;border:0'", "f.style.height='100px'"),
    ] {
        let body = format!(
            "<script>var heard = []; onmessage = e => heard.push(e.data)</script>
            <iframe id=f src=https://chart.example/ {attr}></iframe>"
        );
        let (mut p, asked) = seen(&body);
        assert!(asked.is_empty(), "{attr}: {asked:?}");
        ask(&mut p, expand);
        settle(&mut p);
        assert_eq!(
            ask(&mut p, "heard.join()"),
            "https://chart.example",
            "{attr}"
        );
        ask(&mut p, "f.style.height='180px'");
        settle(&mut p);
        assert_eq!(
            ask(&mut p, "heard.join()"),
            "https://chart.example",
            "{attr}"
        );
        assert_eq!(ask(&mut p, "String(f.contentDocument)"), "null");
    }
}

#[test]
fn another_source_supersedes_the_page_of_a_collapsed_frame() {
    let (mut p, asked) = seen(
        "<script>var heard = []; onmessage = e => heard.push(e.data)</script>
        <iframe id=f hidden src=https://old.example/></iframe>",
    );
    assert!(asked.is_empty());
    ask(
        &mut p,
        "f.src='https://new.example/'; f.removeAttribute('hidden')",
    );
    settle(&mut p);
    assert_eq!(ask(&mut p, "heard.join()"), "https://new.example");
}

#[test]
fn visible_frames_get_first_use_of_the_limited_foreign_frame_budget() {
    let hidden =
        "<div style='display:none'><iframe src=https://ask.example/></iframe></div>".repeat(6);
    let body = format!("{hidden}<iframe src=https://chart.example/></iframe>");
    let (_, asked) = seen(&body);
    assert_eq!(asked.len(), 6);
    assert_eq!(asked[0], "https://chart.example/");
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

#[test]
fn a_frame_whose_page_has_animated_something_is_given_back_too() {
    let (mut p, _) = shown(Frames::All, "<div id=box></div>", INNER);
    let script = "box.innerHTML = '<iframe></iframe>';
        d = box.firstChild.contentDocument;
        d.body.animate([{ opacity: 0 }, { opacity: 1 }], 10);
        d.timeline.mine = 1; 0";
    for _ in 0..5 {
        ask(&mut p, script);
        p.run(Duration::from_millis(50));
    }
    p.vm.collect_garbage();
    // The clock of a page that is there is the same one all along.
    assert_eq!(ask(&mut p, "d.timeline.mine"), "1");
    ask(&mut p, "d = null; box.innerHTML = ''");
    p.run(Duration::from_millis(50));
    p.vm.collect_garbage();
    p.vm.collect_garbage();
    let left = page(&mut p.vm).windows.iter().flatten().count();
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
    p.pass(Duration::from_millis(500));
}
fn tab(p: &mut LivePage) {
    let key = crate::ui::Key::named("Tab");
    p.act(|vm| crate::ui::key_down(vm, &key, false).map(|_| ()));
}

#[test]
fn a_listener_of_a_page_that_has_gone_hears_nothing_more() {
    let (mut p, _) = shown(Frames::All, "<iframe id=f></iframe>", "<p>");
    let script = "heard = 0; const d = f.contentDocument; d.open();
        d.write('<script>top.addEventListener(\"foo\", () => top.heard++)</' + 'script>');
        const send = () => dispatchEvent(new Event('foo'));
        send(); f.contentWindow.location = 'about:blank'; send(); heard";
    assert_eq!(ask(&mut p, script), "2");
    settle(&mut p);
    assert_eq!(ask(&mut p, "send(); heard"), "2");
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
fn a_page_that_is_left_is_told_that_it_is_no_longer_seen() {
    let mut p = opening(
        "said = [];
        const w = a.contentWindow, d = a.contentDocument;
        const hear = e => said.push(e.type + ' ' + d.visibilityState + ' ' + d.hidden);
        for (const [on, kind] of [[w, 'unload'], [d, 'visibilitychange'], [w, 'pagehide']])
            on.addEventListener(kind, hear);
        a.src = '/next'",
    );
    assert_eq!(
        ask(&mut p, "said.join()"),
        "pagehide visible false,visibilitychange hidden true,unload hidden true"
    );
}

#[test]
fn a_frame_that_is_taken_out_hears_that_it_is_left_and_that_nobody_sees_it() {
    let mut p = opening(
        "said = [];
        const f = a;
        f.contentWindow.onpagehide = f.contentWindow.onunload = () => said.push('left');
        f.contentDocument.onvisibilitychange = () => {
            said.push(f.isConnected);
            document.body.append(f);
        };
        f.remove();
        said.push(f.isConnected, 'after')",
    );
    assert_eq!(ask(&mut p, "said.join()"), "left,false,left,true,after");
}

#[test]
fn a_frame_that_is_not_shown_for_a_while_is_where_it_was_afterwards() {
    let inner = "<div style='height: 9000px'></div>";
    let frames = Frames::All;
    let (mut p, _) = shown(frames, "<iframe id=a src=x></iframe>", inner);
    let script = "const w = a.contentWindow, out = []; w.scrollTo(0, 500);
        for (const how of ['', 'none', '']) {
            a.style.display = how; w.scrollY; a.offsetTop;
        }
        out.push(w.scrollY); out.join()";
    assert_eq!(ask(&mut p, script), "500");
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
fn a_window_answers_for_its_frames_by_number_and_nothing_can_take_their_place() {
    let (mut p, _) = shown(Frames::SameOrigin, TWO, INNER);
    for (script, want) in [
        (
            "[0 in window, 2 in window, window[0] === a.contentWindow].join()",
            "true,false,true",
        ),
        (
            "window[0] = 1; window[2] = 5; [window[0] === frames[0], window[2]].join()",
            "true,",
        ),
        ("Object.keys(window).slice(0, 2).join()", "0,1"),
        ("Reflect.preventExtensions(window)", "false"),
        ("Reflect.defineProperty(window, '1', {value: 1})", "false"),
        ("Reflect.preventExtensions(location)", "false"),
        ("a.remove(); [length, 1 in window].join()", "1,false"),
    ] {
        assert_eq!(ask(&mut p, script), want, "{script}");
    }
}

fn telling(body: &str, says: &'static [(&'static str, &'static str)]) -> LivePage {
    let inner = "<script>top.postMessage([...location.ancestorOrigins].join() + ' ' +
        document.referrer + ' ' + originAgentCluster + ' ' + origin, '*')</script>";
    let script = "<script>var told = []; onmessage = e => told.push(e.data)</script>";
    let options = Options {
        frames: Frames::All,
        ..Options::default()
    };
    shown_saying(options, &format!("{script}{body}"), inner, says).0
}

#[test]
fn a_frame_knows_the_pages_around_it_unless_its_element_keeps_them_to_itself() {
    let from = |more: &str| format!("<iframe src=https://other.example/ {more}></iframe>");
    let mut p = telling(&from(""), &[]);
    let of = "https://example.com";
    let own = "https://other.example";
    assert_eq!(
        ask(&mut p, "told.join()"),
        format!("{of} {of}/ false {own}")
    );
    let mut p = telling(&from("referrerpolicy=no-referrer"), &[]);
    assert_eq!(ask(&mut p, "told.join()"), format!("null  false {own}"));
    // Only one kind of frame has the attribute.
    // A page that has a body already takes none from the parser.
    let old = "<script>const set = document.createElement('frameset');
        const one = set.appendChild(document.createElement('frame'));
        one.setAttribute('referrerpolicy', 'no-referrer');
        one.src = 'https://other.example/';
        document.body.replaceWith(set)</script>";
    let mut p = telling(old, &[]);
    assert_eq!(
        ask(&mut p, "told.join()"),
        format!("{of} {of}/ false {own}")
    );
    // The page in front has nobody around it.
    assert_eq!(ask(&mut p, "location.ancestorOrigins.length"), "0");
    let same = "location.ancestorOrigins === location.ancestorOrigins";
    assert_eq!(ask(&mut p, same), "true");
}

#[test]
fn a_server_can_put_its_own_page_in_a_sandbox() {
    let says = &[("Content-Security-Policy", "sandbox allow-scripts")];
    let mut p = telling("<iframe id=a src=/near></iframe>", says);
    let of = "https://example.com";
    assert_eq!(ask(&mut p, "told.join()"), format!("{of} {of}/ true null"));
    assert_eq!(ask(&mut p, "String(a.contentDocument)"), "null");
    let says = &[("Content-Security-Policy", "sandbox")];
    let mut p = telling("<iframe src=/near></iframe>", says);
    assert_eq!(ask(&mut p, "told.length"), "0");
}

#[test]
fn pages_that_ask_to_stand_apart_are_not_let_in_by_a_shared_domain() {
    let says = &[("Origin-Agent-Cluster", "?1")];
    let mut p = telling("<iframe src=https://near.example.com/></iframe>", says);
    let told = "https://example.com https://example.com/ true https://near.example.com";
    assert_eq!(ask(&mut p, "told.join()"), told);
    let script = "document.domain = 'example.com';
        try { frames[0].document; 'open' } catch (e) { e.name }";
    assert_eq!(ask(&mut p, script), "SecurityError");
}

#[test]
fn a_picture_in_a_frame_is_a_page_with_nothing_but_the_picture() {
    let says = &[("Content-Type", "image/png")];
    let mut p = telling("<iframe id=a src=/near></iframe>", says);
    let script = "(d => [d.contentType, d.compatMode, d.body.childNodes.length,
        d.body.firstChild.src].join())(a.contentDocument)";
    assert_eq!(
        ask(&mut p, script),
        "image/png,CSS1Compat,1,https://example.com/near"
    );
}

#[test]
fn what_cannot_be_shown_in_a_frame_is_not_to_be_looked_into() {
    let says = &[("Content-Type", "application/pdf")];
    let mut p = telling("<iframe id=a src=/near></iframe>", says);
    assert_eq!(ask(&mut p, "String(a.contentDocument)"), "null");
}

#[test]
fn a_frame_keeps_the_name_it_began_with_when_its_attribute_changes() {
    let (mut p, _) = shown(
        Frames::SameOrigin,
        "<iframe id=a name=one src=/near></iframe>",
        INNER,
    );
    let script = "a.name = 'two'; [a.contentWindow.name, typeof one].join()";
    assert_eq!(ask(&mut p, script), "one,object");
}

#[test]
fn the_address_of_a_page_of_another_site_can_be_set_and_not_read() {
    let (mut p, _) = shown(Frames::All, TWO, INNER);
    let script = "(l => {
        try { l.href; return 'read'; } catch (e) {
            return e.name + Object.getOwnPropertyDescriptor(l, 'href').get;
        }
    })(b.contentWindow.location)";
    assert_eq!(ask(&mut p, script), "SecurityErrorundefined");
}

#[test]
fn a_page_that_changes_its_address_without_end_is_not_heeded_from_some_point_on() {
    let (mut p, _) = shown(Frames::SameOrigin, "", INNER);
    let script = "for (let n = 1; n < 5000; n++) history.replaceState(n, '');
        history.state";
    assert_eq!(ask(&mut p, script), "200");
}

#[test]
fn stopping_a_page_stops_its_frames_which_then_say_nothing() {
    let (mut p, _) = shown(Frames::SameOrigin, "<iframe id=a></iframe>", INNER);
    let script = "var heard = 0; a.onload = () => heard++;
        a.src = '/near'; window.stop();";
    p.eval(script).unwrap();
    settle(&mut p);
    let after = "[heard, a.contentWindow.location.href].join()";
    assert_eq!(ask(&mut p, after), "0,about:blank");
}

#[test]
fn an_address_is_meant_as_the_page_reads_it_that_asks_for_it() {
    let (mut p, asked) = shown(
        Frames::SameOrigin,
        "<base href=/deep/><iframe id=a></iframe>",
        INNER,
    );
    assert!(asked.is_empty());
    p.eval("a.contentWindow.location = 'there'").unwrap();
    settle(&mut p);
    let script = "a.contentWindow.location.pathname";
    assert_eq!(ask(&mut p, script), "/deep/there");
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

#[test]
fn a_lazy_frame_is_fetched_when_it_is_near() {
    let options = Options {
        frames: Frames::All,
        book: Some(Rc::new(kobo_paint::FontBook::new())),
        frame: Duration::from_millis(1),
        ..Options::default()
    };
    let body = "<div style='height:20000px'></div><iframe id=a loading=lazy src=/near></iframe>";
    let (mut p, asked) = shown_with(options, body, INNER);
    assert!(asked.is_empty(), "{asked:?}");
    let where_it_is = "a.contentWindow.location.href";
    assert_eq!(ask(&mut p, where_it_is), "about:blank");
    p.eval("a.scrollIntoView()").unwrap();
    for _ in 0..5 {
        settle(&mut p);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(ask(&mut p, where_it_is), "https://example.com/near");
}

#[test]
fn a_frame_that_a_script_writes_into_does_not_run_the_address_it_began_with() {
    let body =
        "<script>var ran = 0</script><iframe id=a src='javascript:void parent.ran++'></iframe>
        <script>a.contentDocument.write('own'); a.contentDocument.close()</script>";
    let (mut p, _) = shown(Frames::SameOrigin, body, INNER);
    let script = "[ran, a.contentDocument.body.textContent].join()";
    assert_eq!(ask(&mut p, script), "0,own");
}

#[test]
fn a_window_is_told_of_what_its_own_functions_throw_whoever_calls_them() {
    let (mut p, _) = shown(Frames::SameOrigin, "<iframe id=a></iframe>", INNER);
    let script = "var told = []; onerror = m => { told.push('page ' + m); return true };
        a.contentWindow.onerror = m => { told.push('frame ' + m); return true };
        a.contentWindow.setTimeout(() => { throw 1 });
        setTimeout(a.contentWindow.Function('throw 2'), 5);";
    p.eval(script).unwrap();
    settle(&mut p);
    let told = ask(&mut p, "told.join()");
    assert!(
        told.starts_with("page ") && told.contains(",frame "),
        "{told}"
    );
}

#[test]
fn a_page_reads_the_subtitles_of_another_site_only_when_both_agree() {
    let free: &[_] = &[("Access-Control-Allow-Origin", "*")];
    let of = |player: &str, says| {
        let body = format!(
            "<video {player}><track id=t src=https://other.example/a.vtt></video>
            <script>t.track.mode = 'hidden'</script>"
        );
        let options = Options::default();
        let text = "WEBVTT\n\n00:00.000 --> 00:01.000\nsaid";
        let (mut p, asked) = shown_saying(options, &body, text, says);
        let script = "t.readyState === 2 ? t.track.cues[0].text : 'nothing'";
        (ask(&mut p, script), asked.len())
    };
    assert_eq!(of("crossorigin", free), ("said".into(), 1));
    assert_eq!(of("crossorigin", &[]), ("nothing".into(), 1));
    // Without a word from the player the site is not even asked.
    assert_eq!(of("", free), ("nothing".into(), 0));
}

#[test]
fn a_script_in_an_address_that_goes_elsewhere_is_followed_rather_than_shown() {
    // What it sets is also the text that it gives.
    let body = "<iframe id=a name=inner></iframe>
        <a id=go target=inner href=\"javascript:location.href='/near'\">go</a>";
    let (mut p, _) = shown(Frames::SameOrigin, body, INNER);
    ask(&mut p, "go.click()");
    settle(&mut p);
    let script = "[a.contentWindow.location.href, a.contentDocument.body.innerText.trim()].join()";
    assert_eq!(ask(&mut p, script), "https://example.com/near,inside");
}

#[test]
fn an_opened_window_sent_to_the_empty_page_has_a_body_as_soon_as_it_is_there() {
    let mut p = opening(
        "seen = ''; w = open('/other', 'more');
        w.onload = () => { open('about:blank', 'more'); look() };
        look = () => { if (w.location.href !== 'about:blank') return setTimeout(look);
            seen = String(w.document.head && w.document.body.outerHTML) }",
    );
    assert_eq!(ask(&mut p, "seen"), "<body></body>");
}

#[test]
fn a_page_hears_how_long_a_picture_in_a_frame_took() {
    let kind: &[_] = &[("Content-Type", "image/png")];
    let body = "<iframe src=/near></iframe>";
    let (mut p, _) = shown_saying(Options::default(), body, "", kind);
    let script = "performance.getEntriesByType('resource')
        .map(e => e.initiatorType + ' ' + e.name).join()";
    assert_eq!(ask(&mut p, script), "iframe https://example.com/near");
}

#[test]
fn a_frame_may_fill_the_screen_as_its_element_said_when_it_was_sent_there() {
    struct Free;
    impl crate::shell::Shell for Free {
        fn may_fill(&mut self) -> bool {
            true
        }
    }
    let may = |attrs: &str, then: &str| {
        // The first of two addresses counts.
        let body = format!("<iframe id=a {attrs} src=https://a.example/></iframe>");
        let inner = "<script>onmessage = e => {
            if (e.data) location.href = e.data;
            else parent.postMessage(document.fullscreenEnabled, '*') }</script>";
        let (mut p, _) = shown(Frames::All, &body, inner);
        crate::shell::set_shell(&mut p.vm, Box::new(Free));
        ask(&mut p, "onmessage = e => said = e.data; said = 'nothing'");
        ask(&mut p, then);
        settle(&mut p);
        ask(&mut p, "a.contentWindow.postMessage('', '*')");
        settle(&mut p);
        ask(&mut p, "String(said)")
    };
    assert_eq!(may("", ""), "false");
    assert_eq!(may("allowfullscreen", ""), "true");
    // It counts from the next page on.
    assert_eq!(may("", "a.allowFullscreen = true"), "false");
    let again = "a.allowFullscreen = true; a.src = 'https://a.example/2'";
    assert_eq!(may("", again), "true");
    // Only for where the element leads, not for where that goes on to.
    let on = "a.contentWindow.postMessage('https://b.example/', '*')";
    assert_eq!(may("allow=fullscreen", ""), "true");
    assert_eq!(may("allow=fullscreen", on), "false");
    let sandbox = "allow=fullscreen sandbox=allow-scripts";
    let near = "a.contentWindow.postMessage('https://a.example/2', '*')";
    assert_eq!(may(sandbox, ""), "true");
    assert_eq!(may(sandbox, near), "false");
    let itself = "allow=fullscreen src=\"data:text/html,<script>onmessage = () => \
        parent.postMessage(document.fullscreenEnabled, '*')</script>\"";
    assert_eq!(may(itself, ""), "true");
}

#[test]
fn a_page_is_only_as_safe_as_the_pages_that_it_is_in() {
    let hears = "<script>onmessage = e => { heard = e.data }; heard = ''</script>";
    let inner =
        "<script>top.postMessage(isSecureContext + ' ' + typeof crypto.subtle, '*')</script>";
    let made = "<iframe id=f></iframe><script>
        const inner = '<script>top.postMessage(isSecureContext, \"*\")</' + 'script>';
        f.src = URL.createObjectURL(new Blob([inner], { type: 'text/html' }))</script>";
    let (mut p, _) = shown(Frames::All, &format!("{hears}{made}"), "");
    assert_eq!(ask(&mut p, "heard"), "true");

    let net = Answers {
        page: inner,
        ..Answers::default()
    };
    let options = Options {
        frames: Frames::All,
        ..Options::default()
    };
    let mut p = LivePage::new("http://example.com/", options, Box::new(net));
    p.read(&format!(
        "{hears}<iframe src=https://example.org/></iframe>"
    ));
    p.end();
    p.run(Duration::from_millis(500));
    assert_eq!(ask(&mut p, "heard"), "false undefined");
}

#[test]
fn a_frame_that_is_taken_out_may_still_send_what_somebody_has_to_know() {
    let (mut p, asked) = shown_with(
        Options {
            frames: Frames::All,
            ..Options::default()
        },
        "<iframe id=f src=/near></iframe><script>onmessage = e => heard = e.data; onload = () => {
            const w = f.contentWindow;
            w.onpagehide = () => {
                w.fetch('/kept', { keepalive: true });
                w.fetch('/dropped');
                w.fetchLater('/later');
                parent.postMessage('gone', '*');
            };
            f.remove() }</script>",
        "<p>",
    );
    assert_eq!(ask(&mut p, "heard"), "gone");
    assert!(
        asked.contains(&"https://example.com/kept".to_string())
            && asked.contains(&"https://example.com/later".to_string()),
        "{asked:?}"
    );
    // One that takes out its like for each that is taken out comes to an end.
    let script = "n = 0; more = () => {
            const f = document.body.appendChild(document.createElement('iframe'));
            f.onload = () => {
                f.contentWindow.onunload = () => { n++; more(); more() };
                f.remove() };
            f.src = '/near' };
        more()";
    ask(&mut p, script);
    settle(&mut p);
    assert_eq!(ask(&mut p, "n > 0"), "true");
}

#[test]
fn the_body_of_an_answer_from_another_window_is_of_that_windows_kinds() {
    let options = Options {
        frames: Frames::All,
        ..Options::default()
    };
    let (mut p, _) = shown_with(options, "<iframe id=f></iframe>", "<p>");
    p.eval(
        "const w = f.contentWindow; heard = ''; for (const as of ['arrayBuffer', 'json', 'blob']) {
            const kind = {arrayBuffer: 'ArrayBuffer', json: 'Object', blob: 'Blob'}[as];
            Response.prototype[as].call(new w.Response('{}')).then(
                v => heard += [v instanceof w[kind], v instanceof window[kind]] + ' ') }",
    )
    .unwrap();
    p.run(Duration::from_millis(100));
    assert_eq!(ask(&mut p, "heard"), "true,false true,false true,false ");
}

#[test]
fn a_frame_that_asked_about_its_size_or_for_a_file_early_is_given_back() {
    let media = "<script>
        matchMedia('(min-width: 1px)').addEventListener('change', () => {})</script>";
    let early = "<link rel=preload as=script href=/later.js>";
    let mut left = Vec::new();
    for body in ["", media, early] {
        let options = Options {
            frames: Frames::All,
            preloads: true,
            ..Options::default()
        };
        let (mut p, _) = shown_with(options, "<div id=box></div>", body);
        ask(&mut p, "box.innerHTML = '<iframe src=/near></iframe>'");
        settle(&mut p);
        let script = "box.firstChild.contentDocument.links;
            old = new WeakRef(box.firstChild.contentDocument); box.innerHTML = ''";
        ask(&mut p, script);
        settle(&mut p);
        p.vm.collect_garbage();
        p.vm.collect_garbage();
        left.push(ask(&mut p, "typeof old.deref()"));
    }
    assert_eq!(left, ["undefined"; 3]);
}

#[test]
fn what_moves_in_a_frame_hangs_on_the_size_that_it_has_by_now() {
    let inner = "<style>@keyframes k { to { color: green } }
        @media (min-width: 300px) { p { animation: k 1s } }</style><p id=t>text</p>";
    let body = "<iframe id=a src=/near style='width: 200px'></iframe>";
    let (mut p, _) = shown(Frames::All, body, inner);
    let script = "const t = a.contentDocument.getElementById('t'), before = t.getAnimations();
        a.style.width = '400px'; [before.length, t.getAnimations().length].join()";
    assert_eq!(ask(&mut p, script), "0,1");
}
#[test]
fn a_frame_that_never_had_a_page_hears_nothing_when_it_is_taken_out() {
    let (mut p, _) = shown(Frames::All, "<iframe id=a></iframe>", "");
    let script = "said = []; a.contentWindow.onpagehide = () => said.push('left');
        a.contentWindow.onunload = () => said.push('left'); a.remove(); said.length";
    assert_eq!(ask(&mut p, script), "0");
}

#[test]
fn a_window_whose_page_keeps_to_itself_is_closed_for_whoever_opened_it() {
    const SAYS: &[(&str, &str)] = &[("Cross-Origin-Opener-Policy", "same-origin")];
    for (says, there) in [(&[][..], "false,1,true"), (SAYS, "true,0,false")] {
        let options = Options {
            frames: Frames::All,
            popups: true,
            ..Options::default()
        };
        let inner = "<iframe></iframe>";
        let (mut p, _) = shown_saying(options, "", inner, says);
        assert_eq!(
            ask(
                &mut p,
                "w = open('/own', 'name'); [w.closed, w.length].join()"
            ),
            "false,0"
        );
        settle(&mut p);
        let script = "[w.closed, w.length, w === open('', 'name')].join()";
        assert_eq!(ask(&mut p, script), there);
    }
}

#[test]
fn moving_an_iframe_preserves_its_window_index() {
    let (mut p, _) = shown(
        Frames::All,
        "<iframe id=a></iframe><iframe id=b></iframe>",
        "",
    );
    let script = "(() => {
        const first = frames[0], second = frames[1];
        document.body.moveBefore(b, a);
        return document.querySelector('iframe') === b &&
            frames[0] === first && frames[1] === second && a.contentWindow === first;
    })()";
    assert_eq!(ask(&mut p, script), "true");
}

#[test]
fn a_page_that_takes_care_shows_no_frame_whose_page_does_not() {
    const TAKES: (&str, &str) = ("Cross-Origin-Embedder-Policy", "require-corp");
    const LENT: (&str, &str) = ("Cross-Origin-Resource-Policy", "cross-origin");
    let cares = [(TAKES.0.to_string(), TAKES.1.to_string())];
    for (says, near, far) in [
        (&[][..], "null", 0),
        (&[TAKES][..], "inside", 0),
        (&[TAKES, LENT][..], "inside", 1),
    ] {
        let options = Options {
            frames: Frames::All,
            headers: cares.to_vec(),
            ..Options::default()
        };
        let body = format!("<script>got = []; onmessage = e => got.push(e.origin)</script>{TWO}");
        let (mut p, _) = shown_saying(options, &body, INNER, says);
        let script = "String(a.contentDocument && a.contentDocument.body.innerText.trim() || null)";
        assert_eq!(ask(&mut p, script), near);
        let script = "got.filter(o => o === 'https://ads.example').length";
        assert_eq!(ask(&mut p, script), far.to_string());
    }
}

#[test]
fn intersection_entries_belong_to_the_observer_window() {
    let (mut p, _) = shown(Frames::All, "", "<p>inside</p>");
    let before = "const from = performance.now(); while (performance.now() < from + 30);
        const f = document.createElement('iframe'); f.src = '/near'; document.body.append(f)";
    ask(&mut p, before);
    settle(&mut p);
    let watch = "const w = f.contentWindow, target = f.contentDocument.body;
        let here, there;
        const a = new IntersectionObserver(entries => here = entries[0]);
        const b = new w.IntersectionObserver(entries => there = entries[0]);
        a.observe(target); b.observe(target)";
    assert_eq!(ask(&mut p, watch), "undefined");
    settle(&mut p);
    let seen = "const gap = w.performance.timeOrigin - performance.timeOrigin;
        [here instanceof IntersectionObserverEntry, there instanceof w.IntersectionObserverEntry,
         gap >= 30, Math.abs(here.time - there.time - gap) < 1,
         here.target === target, there.target === target].join()";
    assert_eq!(ask(&mut p, seen), "true,true,true,true,true,true");
}

#[test]
fn the_clock_of_a_frame_begins_with_its_page() {
    let (mut p, _) = shown(Frames::All, "", "");
    let before = "const from = performance.now(); while (performance.now() < from + 30);
        const f = document.createElement('iframe'); f.src = '/near'; document.body.append(f)";
    ask(&mut p, before);
    settle(&mut p);
    let script = "const own = f.contentWindow.performance;
        const [n] = own.getEntriesByType('navigation');
        [own.timeOrigin >= performance.timeOrigin + 30, own.now() < performance.now() - 29,
            n.type, n.redirectCount, n.unloadEventStart, n.responseEnd > 0,
            n.loadEventEnd >= n.responseEnd, own.navigation.type].join()";
    assert_eq!(ask(&mut p, script), "true,true,navigate,0,0,true,true,0");
    ask(&mut p, "f.contentWindow.location.reload()");
    settle(&mut p);
    let script = "const [m] = f.contentWindow.performance.getEntriesByType('navigation');
        [m.type, m.unloadEventStart > 0, m.unloadEventEnd >= m.unloadEventStart].join()";
    assert_eq!(ask(&mut p, script), "reload,true,true");
}

/// Goes on to another page once the first one has been drawn, and tells what
/// both of them have heard.
fn passed(inner: &'static str) -> String {
    let body = "<script>var said = [], left = false</script><iframe id=a src=/one></iframe>";
    let options = Options {
        frames: Frames::All,
        ..Options::default()
    };
    let (mut p, _) = shown_with(options, body, inner);
    settle(&mut p);
    ask(
        &mut p,
        "left = true; a.contentWindow.location.href = '/two'",
    );
    settle(&mut p);
    ask(&mut p, "said.join()")
}

#[test]
fn a_page_passes_into_the_next_one_where_both_ask_for_it() {
    let inner = "<style>@view-transition { navigation: auto; types: a b\\ c }</style><p>x</p>
        <script>requestAnimationFrame(() => {});
        onpageswap = e => parent.said.push('swap', e.viewTransition.types.has('b c'),
            e.activation.navigationType, e.activation.entry.url,
            e.activation.from === navigation.currentEntry);
        onpagehide = () => parent.said.push('hide');
        if (parent.left) {
            requestAnimationFrame(() => parent.said.push('frame'));
            onpagereveal = ({ viewTransition: t }) => {
                parent.said.push('reveal', [...t.types].join('/'));
                t.updateCallbackDone.then(() => parent.said.push('changed'));
                t.ready.then(() => parent.said.push(
                    getComputedStyle(document.documentElement, '::view-transition-old(root)').position));
                t.finished.then(() => parent.said.push('finished'));
            };
        }</script>";
    assert_eq!(
        passed(inner),
        "swap,true,push,https://example.com/two,true,hide,reveal,a/b c,changed,absolute,frame,finished"
    );
}

#[test]
fn a_page_that_asks_for_no_passing_still_hears_of_the_change() {
    let inner = "<style>@view-transition { navigation: auto }
        @view-transition { types: a }</style><p>x</p><script>
        onpageswap = e => parent.said.push(e.type, e.viewTransition);
        onpagereveal = e => parent.said.push(e.type, e.viewTransition)</script>";
    assert_eq!(passed(inner), "pagereveal,,pageswap,,pagereveal,");
}

#[test]
fn a_page_may_keep_itself_from_passing_into_the_next() {
    let inner = "<style>@view-transition { navigation: auto }</style><p>x</p><script>
        requestAnimationFrame(() => {});
        onpageswap = e => e.viewTransition.skipTransition();
        if (parent.left) onpagereveal = e => parent.said.push(e.viewTransition)</script>";
    assert_eq!(passed(inner), "");
}

fn with_windows(kept_pages: usize) -> Options {
    Options {
        frames: Frames::All,
        popups: true,
        kept_pages,
        ..Options::default()
    }
}

#[test]
fn a_page_that_was_put_aside_is_as_it_was_when_its_window_goes_back() {
    const GOES: &str = "<script>onpageshow = e => {
        localStorage.log = (localStorage.log || '') + location.pathname + e.persisted + ' ';
        if (e.persisted || localStorage.log.length > 60) return;
        setTimeout(() => location.pathname == '/one' ? location = '/two' : history.back(), 20);
    }</script>";
    let (mut p, _) = shown_with(with_windows(2), "", GOES);
    ask(&mut p, "open('/one', '', 'noopener')");
    settle(&mut p);
    settle(&mut p);
    let log = ask(&mut p, "localStorage.log");
    assert_eq!(log, "/onefalse /twofalse /onetrue ");
}

#[test]
fn a_page_that_was_put_aside_keeps_its_own_clock_and_what_it_was_told_of_itself() {
    const GOES: &str = "<script>const own = performance.timeOrigin;
        performance.mark('here');
        onpageshow = e => {
            const [n] = performance.getEntriesByType('navigation');
            const seen = performance.getEntriesByType('visibility-state').map(e => e.name);
            localStorage.log = [localStorage.log || '', location.pathname, n.type,
                performance.timeOrigin === own, performance.getEntriesByName('here').length,
                ...seen].join(' ');
            if (e.persisted) return;
            setTimeout(() => location.pathname == '/one' ? location = '/two' : history.back(), 20);
        }</script>";
    let (mut p, _) = shown_with(with_windows(2), "", GOES);
    ask(&mut p, "open('/one', '', 'noopener')");
    settle(&mut p);
    settle(&mut p);
    let log = ask(&mut p, "localStorage.log");
    let first = " /one navigate true 1 visible /two navigate true 1 visible";
    let again = " /one navigate true 1 visible hidden visible";
    assert_eq!(log, format!("{first}{again}"));
}

#[test]
fn the_steps_of_a_frame_still_count_when_the_page_around_it_has_gone() {
    let (mut p, _) = shown_with(with_windows(0), "<iframe id=a src=/near></iframe>", "");
    let script = "before = history.length; d = a.contentDocument;
        f = d.createElement('iframe'); f.src = '/in'; d.body.append(f)";
    ask(&mut p, script);
    settle(&mut p);
    ask(&mut p, "f.contentWindow.location = '/further'; ''");
    settle(&mut p);
    ask(&mut p, "a.src = '/other'");
    settle(&mut p);
    assert_eq!(ask(&mut p, "history.length - before"), "2");
}

#[test]
fn a_page_hears_which_one_takes_its_place_if_that_is_of_its_own_origin() {
    for (to, is) in [
        ("/two", "push /two"),
        ("https://other.example/", "null pagehide"),
    ] {
        let (mut p, _) = shown_with(with_windows(0), "<iframe id=a src=/near></iframe>", "");
        let script = format!(
            "said = []; w = a.contentWindow; w.onpagehide = () => said.push('pagehide');
            w.onpageswap = e => said.push(e.activation && e.activation.navigationType + ' '
                + new URL(e.activation.entry.url).pathname); a.src = '{to}'"
        );
        ask(&mut p, &script);
        settle(&mut p);
        let said = ask(&mut p, "said.map(String).join(' ')");
        assert!(said.starts_with(is), "{said}");
    }
}

#[test]
fn a_page_is_told_once_that_it_is_about_to_be_seen() {
    const COUNTS: &str = "<body><script>n = []; onpagereveal = () => n.push('reveal');
        requestAnimationFrame(() => n.push('frame'))</script>";
    let (mut p, _) = shown_with(with_windows(0), "<iframe id=a src=/near></iframe>", COUNTS);
    let script = "a.contentWindow.requestAnimationFrame(() => 0); ''";
    ask(&mut p, script);
    settle(&mut p);
    assert_eq!(ask(&mut p, "a.contentWindow.n.join()"), "reveal,frame");
}

#[test]
fn a_link_to_another_place_on_its_page_leads_there_before_the_click_is_over() {
    const LINK: &str = "<a id=l href=#there>to</a><p id=there>there";
    let (mut p, _) = shown_with(with_windows(0), "<iframe id=a src=/near></iframe>", LINK);
    let script = "a.contentDocument.getElementById('l').click(); a.contentWindow.location.hash";
    assert_eq!(ask(&mut p, script), "#there");
}

#[test]
fn a_frame_from_elsewhere_cannot_send_away_the_one_that_it_is_in() {
    const TRIES: &str = "<script>
        if (origin == 'https://ads.example') {
            try { parent.location = '/mine'; said = 'sent' } catch (e) { said = e.name }
            top.postMessage(said, '*');
        }</script>";
    let body = "<script>got = []; onmessage = e => got.push(e.data)</script><iframe id=a></iframe>";
    let (mut p, _) = shown_with(with_windows(0), body, TRIES);
    let script = "d = a.contentDocument; f = d.createElement('iframe');
        f.src = 'https://ads.example/'; d.body.append(f); ''";
    ask(&mut p, script);
    settle(&mut p);
    assert_eq!(ask(&mut p, "got.join()"), "SecurityError");
}

#[test]
fn a_page_of_another_origin_is_not_told_where_it_is_sent() {
    for (address, is) in [("/near", "1"), ("https://ads.example/", "0")] {
        const COUNTS: &str =
            "<script>navigation.onnavigate = () => top.postMessage('n', '*')</script>";
        let body = format!(
            "<script>n = 0; onmessage = () => n++</script><iframe id=a src={address}></iframe>"
        );
        let (mut p, _) = shown_with(with_windows(0), &body, COUNTS);
        ask(
            &mut p,
            "a.contentWindow.location.href = a.src + '?more'; ''",
        );
        settle(&mut p);
        assert_eq!(ask(&mut p, "n"), is, "{address}");
    }
}

#[test]
fn a_frame_refreshing_itself_uses_its_own_referrer_policy() {
    for (inner, expected) in [
        ("<p>inside", "https://example.com/near?item=5"),
        ("<meta name=referrer content=no-referrer>", ""),
        (
            "<meta name=referrer content=origin>",
            "https://example.com/",
        ),
    ] {
        let body = "<iframe id=a src='/near?item=5#section'></iframe>";
        let (mut p, _) = shown(Frames::All, body, inner);
        assert_eq!(
            ask(&mut p, "a.contentDocument.referrer"),
            "https://example.com/"
        );
        ask(
            &mut p,
            "const old = a.contentDocument;
             const m = old.createElement('meta');
             m.setAttribute('http-equiv', 'refresh');
             m.setAttribute('content', '0');
             old.head.appendChild(m); ''",
        );
        settle(&mut p);
        assert_eq!(ask(&mut p, "old !== a.contentDocument"), "true");
        assert_eq!(ask(&mut p, "a.contentDocument.referrer"), expected);
        assert_eq!(ask(&mut p, "a.contentWindow.location.hash"), "#section");
        assert_eq!(
            ask(
                &mut p,
                "a.contentWindow.performance.getEntriesByType('navigation')[0].type"
            ),
            "reload"
        );
    }
}

#[test]
fn a_page_knows_whether_it_was_loaded_again() {
    let (mut p, _) = shown_with(with_windows(0), "<iframe id=a src=/near></iframe>", "");
    let script = "a.contentWindow.performance.getEntriesByType('navigation')[0].type";
    assert_eq!(ask(&mut p, script), "navigate");
    ask(&mut p, "a.contentWindow.location.reload(); ''");
    settle(&mut p);
    assert_eq!(ask(&mut p, script), "reload");
}

#[test]
fn a_page_opens_no_more_windows_than_there_is_room_for() {
    let options = Options {
        most_windows: 3,
        ..with_windows(0)
    };
    let (mut p, _) = shown_with(options, "", "");
    let script = "Array.from({length: 6}, () => open('about:blank')).filter(w => w).length";
    assert_eq!(ask(&mut p, script), "3");
}

#[test]
fn a_window_opens_for_any_words_that_do_not_mean_it_is_to_be_alone() {
    let (mut p, _) = shown_with(with_windows(0), "", "");
    for (words, is) in [
        ("noopener=0", "true"),
        ("-noopener", "true"),
        ("noopener=1", "false"),
    ] {
        let script = format!("!!open('about:blank', '', '{words}')");
        assert_eq!(ask(&mut p, &script), is, "{words}");
    }
}

#[test]
fn a_form_in_a_sandbox_is_sent_only_where_that_is_allowed() {
    for (words, is) in [
        ("allow-same-origin", "0"),
        ("allow-same-origin allow-forms", "1"),
    ] {
        let body = format!("<iframe id=a sandbox='{words}' src=/near></iframe>");
        let form = "<form action=/sent><input name=q value=1></form>";
        let (mut p, _) = shown_with(with_windows(0), &body, form);
        ask(&mut p, "a.contentDocument.forms[0].submit(); ''");
        settle(&mut p);
        let script = "String(Number(a.contentDocument.URL.endsWith('/sent?q=1')))";
        assert_eq!(ask(&mut p, script), is, "{words}");
    }
}

#[test]
fn a_tap_on_the_page_does_not_let_a_strange_frame_send_the_reader_away() {
    const LEAVES: &str = "<script>onmessage = () => {
        try { top.location = '/gone'; said = 'sent' } catch (e) { said = e.name }
        top.postMessage(said, '*') }</script>";
    let body = "<p id=t>text</p><iframe id=a src=https://ads.example/></iframe>
        <script>got = []; onmessage = e => got.push(e.data)</script>";
    let (mut p, _) = shown_with(with_windows(0), body, LEAVES);
    p.act(|vm| {
        crate::ui::touch_now(vm);
        Ok(())
    });
    ask(&mut p, "a.contentWindow.postMessage('go', '*')");
    settle(&mut p);
    assert_eq!(ask(&mut p, "got.join()"), "SecurityError");
}

#[test]
fn all_messages_of_a_page_in_a_sandbox_are_known_to_be_of_the_same_origin() {
    const TWICE: &str = "<script>for (i of [1, 2]) top.postMessage(i, '*')</script>";
    let body = "<script>got = []; onmessage = e => got.push(Origin.from(e))</script>
        <iframe sandbox=allow-scripts src=/near></iframe><iframe sandbox=allow-scripts src=/near>";
    let (mut p, _) = shown_with(with_windows(0), body, TWICE);
    let script = "got.map(o => got.filter(x => x.isSameOrigin(o)).length).join()";
    assert_eq!(ask(&mut p, script), "2,2,2,2");
}

#[test]
fn a_page_is_still_at_its_own_place_while_it_hears_that_its_window_goes_back() {
    let inner = "<style>@view-transition { navigation: auto }</style><p>x</p><script>
        const at = () => new URL(navigation.currentEntry.url).pathname;
        requestAnimationFrame(() => {});
        if (location.pathname == '/two') {
            onload = () => setTimeout(() => history.back(), 50);
            onpageswap = ({ activation: a, viewTransition: t }) => parent.said.push(
                a.navigationType, new URL(a.entry.url).pathname, a.from === navigation.currentEntry,
                at(), t !== null);
            onpagehide = () => parent.said.push(at());
        }</script>";
    assert_eq!(passed(inner), "traverse,/one,true,/two,true,/two");
}

#[test]
fn a_page_that_was_put_aside_has_ended_its_passing_and_is_passed_into_again() {
    const GOES: &str = "<style>@view-transition { navigation: auto }</style><p>x</p><script>
        const log = t => localStorage.log = (localStorage.log || '') + t + ' ';
        onpageswap = ({ viewTransition: t }) => {
            t.ready.catch(e => log(e.name));
            t.finished.then(() => log('finished'));
        };
        onpagereveal = e => log(location.pathname + !!e.viewTransition);
        onpageshow = e => {
            if (e.persisted) return;
            requestAnimationFrame(() => setTimeout(
                () => location.pathname == '/one' ? location = '/two' : history.back(), 20));
        }</script>";
    let (mut p, _) = shown_with(with_windows(2), "", GOES);
    ask(&mut p, "open('/one', '', 'noopener')");
    settle(&mut p);
    settle(&mut p);
    let log = ask(&mut p, "localStorage.log");
    assert!(
        log.starts_with("/onefalse AbortError finished /twotrue "),
        "{log}"
    );
    assert!(log.contains(" /onetrue"), "{log}");
}

#[test]
fn a_page_that_was_put_aside_goes_when_its_server_wants_nothing_kept() {
    const STAYS: &str = "<script>onpageshow = e => {
        localStorage.log = (localStorage.log || '') + location.pathname + e.persisted + ' ';
        if (!localStorage.log.includes('/two')) setTimeout(() => location = '/two', 20);
    };
    onstorage = e => { if (e.key == 'back') history.back() }</script>";
    for (word, is) in [
        ("cookies", "true"),
        ("prefetchCache", "true"),
        ("cache", "false"),
    ] {
        let (mut p, _) = shown_with(with_windows(2), "", STAYS);
        ask(&mut p, "open('/one', '', 'noopener')");
        settle(&mut p);
        p.act(|vm| {
            let head = crate::net::Head {
                url: "https://example.com/out".into(),
                headers: vec![("Clear-Site-Data".into(), format!("\"{word}\""))],
                ..Default::default()
            };
            crate::clearing::came(vm, crate::windows::MAIN, "", &head, true);
            Ok(())
        });
        ask(&mut p, "localStorage.back = 1");
        settle(&mut p);
        let log = ask(&mut p, "localStorage.log");
        assert_eq!(log, format!("/onefalse /twofalse /one{is} "), "{word}");
    }
}

#[test]
fn what_a_page_sends_as_it_is_put_aside_does_not_keep_it_from_that() {
    const SENDS: &str = "<script>onpageshow = e => {
        localStorage.log = (localStorage.log || '') + location.pathname + e.persisted + ' ';
        if (e.persisted || localStorage.log.length > 60) return;
        setTimeout(() => location.pathname == '/one' ? location = '/two' : history.back(), 20);
    };
    onpagehide = () => navigator.sendBeacon('/left', 'x')</script>";
    let (mut p, _) = shown_with(with_windows(2), "", SENDS);
    ask(&mut p, "open('/one', '', 'noopener')");
    settle(&mut p);
    settle(&mut p);
    let log = ask(&mut p, "localStorage.log");
    assert_eq!(log, "/onefalse /twofalse /onetrue ");
}

#[test]
fn a_page_of_another_site_is_not_asked_where_a_link_sends_it() {
    let inner = "<script>navigation.onnavigate = e => {
        e.preventDefault(); top.postMessage(e.navigationType, '*') }</script>";
    let options = || Options {
        frames: Frames::All,
        ..Options::default()
    };
    for (of, told) in [
        ("https://other.example", ""),
        ("https://example.com", "push"),
    ] {
        let body = format!(
            "<script>var told = []; onmessage = e => told.push(e.data)</script>
            <iframe name=f src={of}/a></iframe><a id=on target=f href={of}/b>on</a>"
        );
        let (mut p, _) = shown_with(options(), &body, inner);
        ask(&mut p, "on.click()");
        p.run(Duration::from_millis(100));
        assert_eq!(ask(&mut p, "told.join()"), told, "{of}");
    }
}

#[test]
fn an_svg_object_measured_before_its_root_arrives_takes_the_drawings_ratio() {
    use std::cell::Cell;
    struct Drawing {
        head: Option<(u64, Head)>,
        sent: Rc<Cell<Option<u64>>>,
    }
    impl Net for Drawing {
        fn start(&mut self, id: u64, request: Request) {
            self.head = Some((
                id,
                Head {
                    status: 200,
                    reason: "OK".into(),
                    url: request.url,
                    headers: vec![("Content-Type".into(), "image/svg+xml".into())],
                },
            ));
        }
        fn cancel(&mut self, _: u64) {}
        fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
            let (id, head) = self.head.take()?;
            self.sent.set(Some(id));
            Some((id, Arrival::Head(head)))
        }
        fn busy(&self) -> bool {
            self.head.is_some()
        }
    }
    let sent = Rc::new(Cell::new(None));
    let net = Drawing {
        head: None,
        sent: sent.clone(),
    };
    let options = Options {
        book: Some(Rc::new(kobo_paint::FontBook::new())),
        ..Options::default()
    };
    let mut p = LivePage::new("https://example.com/", options, Box::new(net));
    p.read("<!doctype html><object id=o height=100 data='/picture.svg'></object>");
    p.end();
    for _ in 0..32 {
        if sent.get().is_some() {
            break;
        }
        p.step(Duration::ZERO);
    }
    let id = sent.get().expect("the headers arrived");
    assert_eq!(ask(&mut p, "o.offsetWidth"), "300");
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 200"/>"#;
    for arrival in [Arrival::Data(svg.to_vec()), Arrival::Done] {
        assert!(crate::frame::arrived(&mut p.vm, id, &arrival));
    }
    p.pass(Duration::from_millis(100));
    assert_eq!(
        ask(&mut p, "[o.offsetWidth, o.offsetHeight].join()"),
        "50,100"
    );
}

#[test]
fn media_queries_are_reported_in_creation_order_after_css_slots_are_reused() {
    let (mut p, _) = shown(Frames::All, "<p></p>", "");
    p.resize(300, 400, 1.0);
    // Give the collector several CSS objects whose slots can be reused.
    p.eval("for (let i = 0; i < 8; i++) getComputedStyle(document.body);")
        .unwrap();
    p.vm.collect_garbage();
    p.eval(
        "let calls = '';
         const first = matchMedia('(min-width: 500px)');
         const second = matchMedia('(min-width: 500px)');
         second.addListener(() => calls += '2');
         first.addListener(() => calls += '1');",
    )
    .unwrap();
    p.resize(600, 400, 1.0);
    assert_eq!(ask(&mut p, "calls"), "12");
}
