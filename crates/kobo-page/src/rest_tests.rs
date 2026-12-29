//! Turns that are put aside in the middle.

use crate::live::{LivePage, Options, Status};
use crate::net::Offline;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

/// What every script in these pages starts with. `spin` takes long enough for
/// the engine to look at the clock a few times.
const START: &str = "<!DOCTYPE html><body><script>
    var log = [];
    const spin = n => { let s = 0; for (let i = 0; i < (n || 25000); i++) s += i; return s };
    const say = x => { spin(); log.push(x) };
    </script>";

fn page(options: Options, html: &str) -> LivePage {
    let mut p = LivePage::new("https://a.test/", options, Box::new(Offline::new()));
    p.read(&format!("{START}{html}"));
    p.end();
    p
}
fn in_pieces() -> Options {
    Options {
        slice: Some(Duration::ZERO),
        ..Options::default()
    }
}
/// Goes on until nothing is left to do. Tells how often a turn was aside.
fn finish(p: &mut LivePage) -> usize {
    let mut aside = 0;
    for _ in 0..100_000 {
        aside += usize::from(p.is_aside());
        match p.step(Duration::ZERO) {
            Status::Busy => {}
            Status::Until(_) => std::thread::sleep(Duration::from_millis(1)),
            _ if p.is_aside() => {}
            _ => return aside,
        }
    }
    panic!("it goes on without end");
}
fn log_of(p: &mut LivePage) -> String {
    p.eval("log.join(' ')").expect("it is a list")
}
/// The page has to do the same whether its turns are put aside or not.
fn same(html: &str) -> usize {
    let mut whole = page(Options::default(), html);
    assert_eq!(finish(&mut whole), 0);
    let mut p = page(in_pieces(), html);
    let aside = finish(&mut p);
    assert_eq!(log_of(&mut p), log_of(&mut whole));
    aside
}
fn node(p: &mut LivePage, id: &str) -> u32 {
    let doc = p.page().main_doc();
    let dom = &p.page().dom;
    dom.by_id(doc, &id.into()).expect("it is there").raw()
}

#[test]
fn a_page_loads_in_the_same_order_when_its_scripts_are_put_aside() {
    let aside = same(
        "<div id=d></div><script>
            document.currentScript.id = 'one';
            for (const kind of ['DOMContentLoaded', 'readystatechange']) {
                document.addEventListener(kind, e => {
                    Promise.resolve().then(() => say('after ' + kind));
                    say(kind + document.readyState + (event === e));
                });
                document.addEventListener(kind, () => say('second ' + kind));
            }
            addEventListener('load', () => { say('load'); throw 'thrown' });
            onload = () => say('second load ' + event.type);
            onerror = m => { say(m); return true };
            addEventListener('pageshow', () => say('shown'));
            say(document.currentScript.id);
            queueMicrotask(() => { say('job'); queueMicrotask(() => say('its job')) });
            queueMicrotask(() => say('second job'));
        </script><p id=p>text</p><script>
            say('second ' + !!document.getElementById('p') + !!document.getElementById('q'));
            document.write('<i id=w></i><script>say(\"written\")<\\/script>');
            say(document.getElementById('w') != null);
        </script><p id=q></p>",
    );
    assert!(aside > 20, "{aside}");
}
#[test]
fn the_microtasks_of_a_script_still_find_it_as_the_one_that_runs() {
    let html = "<script id=one>
            const who = x => say(x + (document.currentScript?.id ?? 'none'));
            who('own ');
            Promise.resolve().then(() => who('job ')).then(() => who('next '));
            setTimeout(() => who('timer '));
        </script><script id=two>
            queueMicrotask(() => who('job '));
            onerror = () => { who('error '); return true };
            throw 'thrown';
        </script><script>who('last ')</script>";
    let mut p = page(Options::default(), html);
    finish(&mut p);
    let log = log_of(&mut p);
    for part in [
        "own one job one next one",
        "error two job two",
        "last ",
        "timer none",
    ] {
        assert!(log.contains(part), "{part}: {log}");
    }
    assert!(same(html) > 3);
}
#[test]
fn everybody_on_the_way_hears_of_an_event_after_one_was_put_aside() {
    let html = "<div id=a><p id=b><a id=c href='#x'>there</a></p></div><script>
        const all = [window, document, a, b, c];
        for (const [i, o] of all.entries()) {
            o.addEventListener('click', e => say('in' + i + e.eventPhase), true);
            o.addEventListener('click', e => {
                say('out' + i + e.eventPhase + (e.currentTarget === o) + (window.event === e));
                Promise.resolve().then(() => say('then' + i + e.eventPhase));
            });
        }
        b.addEventListener('click', () => { say('gone'); b.removeEventListener('click', no) });
        const no = () => log.push('never');
        b.addEventListener('click', no);
        b.addEventListener('click', { handleEvent(e) { say('object'); e.stopImmediatePropagation() } });
        b.addEventListener('click', no);
        c.onclick = () => { say('handler'); return HOW };
        addEventListener('hashchange', () => say('moved' + location.hash));
        document.addEventListener('dblclick', () => say('twice'));
        </script>";
    for how in ["false", "true"] {
        let html = html.replace("HOW", how);
        let mut logs = Vec::new();
        for options in [Options::default(), in_pieces()] {
            let mut p = page(options, &html);
            finish(&mut p);
            let c = node(&mut p, "c");
            assert!(p.tap(c));
            let aside = finish(&mut p);
            assert_eq!(aside > 10, p.page().options.slice.is_some(), "{aside}");
            logs.push(log_of(&mut p));
        }
        assert_eq!(logs[0], logs[1]);
        assert_eq!(logs[0].contains("moved#x"), how == "true");
    }
}
#[test]
fn timers_frames_and_messages_go_on_in_the_same_order() {
    let aside = same(
        "<script>
        setTimeout((a, b) => { say(a + b); Promise.resolve().then(() => say('job')) }, 0, 'a', 'b');
        setTimeout('say(\"text\")', 1);
        let n = 0;
        const t = setInterval(() => { say('every ' + n); if (++n == 3) { clearInterval(t); draw() } }, 1);
        // Only then, as a busy machine may be late with either of them.
        const draw = () => {
            requestAnimationFrame(() => { say('frame'); requestAnimationFrame(() => say('next')) });
            requestAnimationFrame(() => say('same frame'));
        };
        const c = new MessageChannel;
        c.port1.onmessage = e => { say('port ' + e.data); if (e.data < 3) c.port2.postMessage(e.data + 1) };
        c.port2.postMessage(1);
        addEventListener('message', e => say('window ' + e.data));
        postMessage('hello', '*');
        [1, 2, 3].forEach(x => say(x));
        new Promise(done => { say('made'); done() }).then(() => say('done'));
        (async () => { await 0; say('waited'); await 0; say('again') })();
        </script>",
    );
    assert!(aside > 20, "{aside}");
}
#[test]
fn a_script_that_is_called_by_native_code_is_not_put_aside() {
    let aside = same(
        "<div id=d></div><script>
        d.addEventListener('x', () => say('heard'));
        customElements.define('x-y', class extends HTMLElement {
            connectedCallback() { say('connected') }
        });
        new MutationObserver(() => say('seen')).observe(d, { childList: true });
        d.append(document.createElement('x-y'));
        d.dispatchEvent(new Event('x'));
        say([3, 1, 2].sort((a, b) => (spin(), a - b)));
        </script>",
    );
    assert!(aside > 0, "{aside}");
}
#[test]
fn what_is_done_to_the_page_meanwhile_comes_after_the_turn_in_order() {
    let html = "<button id=b>b</button><button id=c>c</button><input id=i><script>
        b.onclick = () => { say('b'); say('still b') };
        c.onclick = () => say('c' + i.value);
        i.oninput = () => say('typed');
        </script>";
    let mut p = page(in_pieces(), html);
    finish(&mut p);
    let [b, c, i] = ["b", "c", "i"].map(|id| node(&mut p, id));
    assert!(p.tap(b) && p.is_aside());
    let text = crate::fill::Entry::Text("word".into());
    assert!(p.fill(i, &text) && p.tap(c) && p.tap(b));
    p.scrolled_to(0.0, 0.0);
    p.resize(300, 400, 1.0);
    assert_eq!(p.step(Duration::ZERO), Status::Busy);
    finish(&mut p);
    assert_eq!(log_of(&mut p), "b still b typed cword b still b");
    // Whoever wants an answer gets it after all that.
    assert!(p.tap(b) && p.tap(c) && p.is_aside());
    assert_eq!(
        p.eval("log.slice(-2).join()").as_deref(),
        Ok("still b,cword")
    );
    assert!(!p.is_aside());
}
#[test]
fn an_element_that_the_turn_has_taken_away_is_not_tapped_afterwards() {
    let html = "<button id=b>b</button><button id=c>c</button><script>
        b.onclick = () => { say('b'); c.remove(); say('gone') };
        c.onclick = () => say('c');
        </script>";
    let mut p = page(in_pieces(), html);
    finish(&mut p);
    let (b, c) = (node(&mut p, "b"), node(&mut p, "c"));
    assert!(p.tap(b) && p.tap(c));
    finish(&mut p);
    assert_eq!(log_of(&mut p), "b gone");
}
#[test]
fn a_page_that_is_left_in_the_middle_of_a_turn_leaves_nothing_behind() {
    let kept = Rc::new(Cell::new(0));
    let count = kept.clone();
    let options = Options {
        pulse: Some(Rc::new(move || {
            count.set(count.get() + 1);
            false
        })),
        ..in_pieces()
    };
    let html = "<button id=b>b</button><script>
        b.onclick = () => { for (;;) say(1) }; b.addEventListener('click', () => say(2));
        </script>";
    let mut p = page(options, html);
    finish(&mut p);
    let b = node(&mut p, "b");
    assert!(p.tap(b) && p.tap(b) && p.is_aside());
    p.later(|p| _ = p.eval("log.push(3)"));
    for _ in 0..5 {
        p.vm.collect_garbage();
        p.step(Duration::ZERO);
    }
    assert!(p.is_aside() && Rc::strong_count(&kept) > 1);
    drop(p);
    assert_eq!(Rc::strong_count(&kept), 1);
}
#[test]
fn repeated_native_list_searches_yield_and_leave_the_next_turn_usable() {
    let options = Options {
        patience: Duration::from_millis(60),
        ..in_pieces()
    };
    let html = format!(
        "<button id=b>b</button>{}<script>
         b.onclick = () => {{
             const items = document.querySelectorAll('i');
             const absent = document.createElement('i');
             for (;;) Array.prototype.indexOf.call(items, absent);
         }};
         </script>",
        "<i></i>".repeat(2048)
    );
    let mut p = page(options, &html);
    finish(&mut p);
    let b = node(&mut p, "b");
    assert!(p.tap(b));
    assert!(finish(&mut p) > 0);
    assert!(matches!(p.news()[..], [crate::Cut::TooLong(_)]));
    assert_eq!(
        p.eval("document.querySelectorAll('i').length").as_deref(),
        Ok("2048")
    );
}

#[test]
fn a_script_without_end_is_ended_after_its_time_and_the_others_still_run() {
    let options = Options {
        patience: Duration::from_millis(60),
        ..in_pieces()
    };
    let html = "<button id=b>b</button><p id=c>c</p><script>
        b.addEventListener('click', () => { for (;;); });
        document.addEventListener('click', e => log.push(e.target.id + e.eventPhase + (event === e)));
        </script>";
    let mut p = page(options, html);
    finish(&mut p);
    let (b, c) = (node(&mut p, "b"), node(&mut p, "c"));
    assert!(p.tap(b));
    assert!(finish(&mut p) > 3);
    assert!(p.page().console.iter().any(|l| l.contains("was ended")));
    // It had four times the patience, as it was put aside in between.
    let news = p.news();
    let most = Duration::from_millis(240);
    assert!(
        matches!(news[..], [crate::Cut::TooLong(t)] if t >= most),
        "{news:?}"
    );
    assert!(p.news().is_empty());
    p.tap(c);
    finish(&mut p);
    assert_eq!(log_of(&mut p), "c3true");
    assert_eq!(p.eval("String(event)").as_deref(), Ok("undefined"));
    assert!(p.page().held.is_empty());
}
#[test]
fn a_link_can_be_asked_where_it_leads_and_whether_a_script_hears_of_the_tap() {
    let html = "<a id=a href='/there'><b id=b>there</b></a><p id=p>no</p>";
    let mut p = page(in_pieces(), html);
    finish(&mut p);
    let (b, none) = (node(&mut p, "b"), node(&mut p, "p"));
    let to = "https://a.test/there".to_string();
    assert_eq!(p.link(b), Some((to.clone(), false)));
    assert_eq!(p.link(none), None);
    assert!(p
        .eval("document.addEventListener('click', () => {})")
        .is_ok());
    assert_eq!(p.link(b), Some((to, true)));
}
#[test]
fn a_page_whose_scripts_went_off_says_why_once() {
    let options = Options {
        patience: Duration::from_millis(20),
        ..in_pieces()
    };
    let html = "<button id=b>b</button><script>b.onclick = () => { for (;;); }</script>";
    let mut p = page(options, html);
    finish(&mut p);
    let b = node(&mut p, "b");
    for _ in 0..3 {
        p.tap(b);
        finish(&mut p);
    }
    let news = p.news();
    assert_eq!(
        (news.len(), news.last()),
        (4, Some(&crate::Cut::OffForTime))
    );
    assert_eq!(p.step(Duration::ZERO), Status::Stopped);

    let options = Options {
        heap: 12 << 20,
        ..in_pieces()
    };
    let html = "<script>var l = []; for (;;) l.push({ a: [1] })</script>";
    let mut p = page(options, html);
    while p.is_aside() {
        p.step(Duration::ZERO);
    }
    assert_eq!(p.news(), [crate::Cut::OffForMemory]);
}

#[test]
fn a_program_can_end_a_turn_that_was_put_aside_and_what_waited_for_it_comes() {
    let html = "<button id=b>b</button><p id=c>c</p><script>
        b.onclick = () => { for (;;); };
        c.onclick = () => log.push('heard');
        Promise.resolve().then(() => log.push('read'));
        for (;;);
        </script><script>log.push('next')</script>";
    let mut p = page(in_pieces(), html);
    while !p.is_aside() {
        p.step(Duration::ZERO);
    }
    assert!(p.end_aside() && !p.is_aside());
    assert!(!p.end_aside());
    finish(&mut p);
    let (b, c) = (node(&mut p, "b"), node(&mut p, "c"));
    // More often than scripts may take too long before all of them are off.
    for _ in 0..5 {
        assert!(p.tap(b) && p.is_aside() && p.tap(c));
        p.step(Duration::ZERO);
        assert!(p.end_aside());
        finish(&mut p);
    }
    let log = log_of(&mut p);
    assert_eq!(log.matches("heard").count(), 5, "{log}");
    assert!(log.contains("next"), "{log}");
    assert_eq!(p.eval("String(event)").as_deref(), Ok("undefined"));
    assert!(p.page().held.is_empty() && p.news().is_empty());
}
#[test]
fn modules_and_what_they_need_run_in_the_same_order() {
    let aside = same(
        "<script type=module src='data:text/javascript,say(\"outer\")' onload='say(\"loaded\")'></script>
        <script type=module>
            import { one } from 'data:text/javascript,say(\"first\");export let one=2;Promise.resolve().then(()=>{say(\"job\");one=3})';
            import two from 'data:text/javascript,say(\"second\");await 0;say(\"waited\");export default spin(9)';
            import 'data:text/javascript,import \"data:text/javascript,say(3)\";say(4)';
            say('body ' + one + two);
            queueMicrotask(() => say('its job'));
            say('end');
        </script>
        <script type=module>
            import 'data:text/javascript,say(\"before\");throw 5';
            log.push('never');
        </script>
        <script type=module>
            say('last');
            try { await import('data:text/javascript,say(\"thrown\");throw 6') } catch (e) { say('caught ' + e) }
            const m = await import('data:text/javascript,say(\"asked for\");export const x=7');
            say(m.x);
            import('data:text/javascript,say(\"not waited for\");await 1;say(\"done\")').then(() => say('told'));
        </script>",
    );
    assert!(aside > 20, "{aside}");
}
#[test]
fn a_module_that_never_ends_is_ended_and_fails_for_all_who_need_it() {
    let options = Options {
        patience: Duration::from_millis(60),
        ..in_pieces()
    };
    let name = "data:text/javascript,for(;;);";
    let html = format!(
        "<script type=module>import '{name}'; log.push('never')</script>
         <script type=module>
            await import('{name}').catch(e => log.push(e.name));
            log.push('on');
         </script>"
    );
    let mut p = page(options, &html);
    assert!(finish(&mut p) > 5);
    assert_eq!(log_of(&mut p), "RangeError on");
    assert!(matches!(p.news()[..], [crate::Cut::TooLong(_)]));
}
#[test]
fn tasks_with_a_priority_and_microtasks_of_a_script_can_be_put_aside() {
    let aside = same(
        "<script>
            scheduler.postTask(() => { say('task'); return 5 }).then(v => say('gave ' + v));
            scheduler.postTask(() => { say('bad'); throw 6 }).catch(e => say('failed ' + e));
            scheduler.postTask(async () => { say('goes'); await scheduler.yield(); say('on') });
            onerror = m => { say(m); return true };
            queueMicrotask(() => { queueMicrotask(() => say('inner')); say('outer'); throw 7 });
            queueMicrotask(() => say('next'));
        </script>",
    );
    assert!(aside > 10, "{aside}");
}
#[test]
fn a_page_without_its_scripts_can_still_be_filled_in_and_opened() {
    let options = Options {
        heap: 12 << 20,
        ..in_pieces()
    };
    let html = "<form><input id=t><textarea id=a>old</textarea><input id=c type=checkbox>
        <label id=l>text <input id=k type=checkbox></label><button id=b>go</button>
        <input id=r1 type=radio name=r value=1 checked><input id=r2 type=radio name=r value=2>
        <select id=s><option value=x>x<option id=y value=y>y</select></form>
        <details id=d><summary id=u><i id=i>more</i></summary>hidden</details>
        <a id=h href='/there'>there</a><p id=p onclick='log.push(1)'>none</p><script>
        for (const k of ['click', 'input', 'change', 'toggle'])
            document.addEventListener(k, e => { log.push(k); e.preventDefault() }, true);
        var l = []; for (;;) l.push({ a: [1] })</script>";
    let mut p = page(options, html);
    finish(&mut p);
    assert_eq!(p.news(), [crate::Cut::OffForMemory]);
    use crate::fill::Entry;
    let text = |s: &str| Entry::Text(s.into());
    let all = ["t", "a", "c", "l", "k", "b", "r2", "s", "d", "i", "h", "p"];
    let [t, a, c, l, k, b, r2, s, d, i, h, none] = all.map(|id| node(&mut p, id));
    let set = [
        (t, text("typed")),
        (a, text("new")),
        (c, Entry::Checked(true)),
    ];
    let choose = [
        (s, Entry::Chosen("y".into())),
        (r2, Entry::Chosen("2".into())),
    ];
    for (n, entry) in set.into_iter().chain(choose) {
        assert!(p.fill(n, &entry), "{entry:?}");
    }
    assert!(p.tap(l) && p.tap(i));
    assert!(!p.tap(b) && !p.tap(h) && !p.tap(none));
    assert_eq!(p.link(h), Some(("https://a.test/there".into(), false)));
    let id = |n: u32| kobo_dom::NodeId::from_raw(n).expect("it is there");
    let value = |p: &mut LivePage, n| crate::forms::value_of(p.page(), id(n)).to_str().to_string();
    assert_eq!([t, a].map(|n| value(&mut p, n)), ["typed", "new"]);
    let y = node(&mut p, "y");
    assert_eq!(crate::forms::shown(&mut p.vm, id(y)).selected, Some(true));
    let ticked = [c, k, r2].map(|n| crate::forms::shown(&mut p.vm, id(n)).checked);
    assert_eq!(ticked, [Some(true); 3]);
    assert!(p.tap(c));
    assert_eq!(crate::forms::shown(&mut p.vm, id(c)).checked, Some(false));
    let open = |p: &mut LivePage| p.page().dom.has_attr(id(d), &kobo_dom::local_name!("open"));
    assert!(open(&mut p));
    assert!(p.tap(i) && !open(&mut p));
    // The form still goes off, as nobody else knows all that is in it.
    assert!(p.send(b));
    finish(&mut p);
    let goes = |ask: &crate::ask::Ask| matches!(ask, crate::ask::Ask::Go(_));
    assert!(p.asks().iter().any(goes));
}
#[test]
fn a_script_that_asks_how_large_something_is_waits_for_the_layout_in_pieces() {
    let html = "<style>.b { width: 50% } .c::before { content: counter(x); counter-increment: x }
            i { display: inline-block; container-type: inline-size; width: 40px }
            @container (width > 30px) { b { padding-left: 3px } }</style>
        <div id=d></div><script>
        const make = n => { for (let k = 0; k < n; k++) {
            const p = document.createElement('p');
            p.className = 'abc'[k % 3];
            p.innerHTML = 'some words <i><b>and</b></i> others '.repeat(k % 7);
            d.append(p) } };
        const p = Promise.resolve();
        make(60);
        log.push(d.offsetHeight, getComputedStyle(d.children[7]).width);
        log.push(getComputedStyle(d.querySelector('b')).paddingLeft);
        p.then(() => { make(5); log.push(d.getBoundingClientRect().height) });
        [3, 9, 14].forEach(k => log.push(d.children[k].offsetTop));
        d.style.width = '120px';
        log.push(d['scrollHeight']);
        requestAnimationFrame(() => { d.style.fontSize = '20px'; log.push(d.clientHeight) });
        </script>";
    let mut logs = Vec::new();
    let mut aside = 0;
    for options in [Options::default(), in_pieces()] {
        let options = Options {
            fonts: Some(Rc::new(kobo_flow::Average)),
            ..options
        };
        let mut p = page(options, html);
        aside = finish(&mut p);
        logs.push(log_of(&mut p));
    }
    assert_eq!(logs[0], logs[1]);
    assert!(aside > 200, "{aside}");
}
#[test]
fn observers_that_take_long_are_put_aside_and_told_in_the_same_order() {
    let html = "<div id=d><b id=b></b></div><script>
        const told = (name, more) => (list, o) => {
            queueMicrotask(() => say('job of ' + name));
            say(name + list.length + (o instanceof self[more]));
            if (name === 'two' && !b.firstChild) { b.append('y'); throw 'thrown' }
        };
        onerror = m => { log.push(m); return true };
        const watch = (name, on) => new MutationObserver(told(name, 'MutationObserver'))
            .observe(on, { childList: true, subtree: true, attributes: true });
        watch('one', d); watch('two', d); watch('three', b);
        const host = document.createElement('p');
        host.attachShadow({ mode: 'open' }).innerHTML = '<slot></slot>';
        host.shadowRoot.firstChild.addEventListener('slotchange', () => say('slot'));
        Promise.resolve().then(() => say('before'));
        d.append(host); host.append('x'); d.title = 't';
        Promise.resolve().then(() => say('after'));
        setTimeout(() => { b.title = 'later'; say('timer') });
        for (const name of ['first', 'second'])
            new IntersectionObserver(told(name, 'IntersectionObserver')).observe(d);
        </script>";
    let aside = same(html);
    assert!(aside > 50, "{aside}");
    let mut p = page(in_pieces(), html);
    finish(&mut p);
    let log = log_of(&mut p);
    let all = "before one3true two3true Uncaught thrown slot after job of one job of two one1true";
    assert!(log.contains(all), "{log}");
}
#[test]
fn a_script_that_measures_in_the_page_of_a_frame_goes_on_as_itself() {
    let html = "<iframe id=f width=100></iframe><script>
        const doc = f.contentDocument, name = 'offsetWidth';
        doc.body.innerHTML = '<p>some words</p>'.repeat(50);
        doc.body.style.margin = 0;
        const own = () => { log.push(self === top, f.offsetWidth > 99) };
        for (let i = 0; i < 9; i++) {
            f.width = 100 + i;
            log.push(doc.body.offsetWidth, doc.body[name], doc.body.firstChild.clientWidth);
            own();
        }
        </script>";
    let mut logs = Vec::new();
    for options in [Options::default(), in_pieces()] {
        let options = Options {
            fonts: Some(Rc::new(kobo_flow::Average)),
            ..options
        };
        let mut p = page(options, html);
        finish(&mut p);
        logs.push(log_of(&mut p));
    }
    assert_eq!(logs[0], logs[1]);
    let all = logs[0].split(' ').count();
    assert_eq!(all, 45, "{}", logs[0]);
}

#[test]
fn a_page_that_sends_itself_messages_without_end_still_loads_and_hears_its_timers() {
    let html = "<script>
        const line = new MessageChannel();
        line.port1.onmessage = () => line.port2.postMessage(0);
        line.port2.postMessage(0);
        setTimeout(() => log.push('timer'), 1);
        addEventListener('load', () => log.push('load'));
        </script><p>words";
    let mut p = page(Options::default(), html);
    for _ in 0..2000 {
        assert_eq!(p.step(Duration::ZERO), Status::Busy);
    }
    let mut said: Vec<_> = log_of(&mut p).split(' ').map(String::from).collect();
    said.sort();
    assert_eq!(said, ["load", "timer"]);
}

/// Nothing that is asked for ever comes.
#[derive(Default)]
struct Mute(usize);
impl crate::net::Net for Mute {
    fn start(&mut self, _: u64, _: crate::net::Request) {
        self.0 += 1;
    }
    fn cancel(&mut self, _: u64) {}
    fn poll(&mut self, _: Duration) -> Option<(u64, crate::net::Arrival)> {
        None
    }
    fn busy(&self) -> bool {
        self.0 > 0
    }
}
/// What `load` has seen after some steps, with and without an end to its wait.
fn told_of_load(waits: Option<Duration>, html: &str) -> String {
    let options = Options {
        load_waits: waits,
        ..Options::default()
    };
    let mut p = LivePage::new("https://a.test/", options, Box::<Mute>::default());
    let hears =
        "<script>addEventListener('load', () => log.push('load', document.readyState))</script>";
    p.read(&format!("{START}{hears}{html}"));
    p.end();
    let began = std::time::Instant::now();
    while began.elapsed() < Duration::from_millis(120) {
        if p.step(Duration::ZERO) != Status::Busy {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    log_of(&mut p)
}
#[test]
fn load_waits_only_so_long_for_pictures_and_for_what_scripts_have_added() {
    let added = "<img src=/far.png><script>
        const s = document.createElement('script'); s.src = '/counts.js'; document.head.append(s);
        </script>";
    let soon = Some(Duration::from_millis(20));
    assert_eq!(told_of_load(soon, added), "load complete");
    assert_eq!(told_of_load(Some(Duration::from_secs(60)), added), "");
    assert_eq!(told_of_load(None, added), "");
    // What the page itself is made of is waited for as the standard has it.
    for own in [
        "<script async src=/app.js></script>",
        "<link rel=stylesheet href=/s.css>",
        "<iframe src=/inner></iframe>",
    ] {
        assert_eq!(told_of_load(soon, &format!("{added}{own}")), "", "{own}");
    }
}
