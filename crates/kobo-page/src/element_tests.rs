//! Tests of forms, dialogs and other elements for what the shared test suite
//! cannot see here: what the program around a page is asked for, and what the
//! reader does.

use crate::ask::Ask;
use crate::net::{Arrival, Net, Request};
use crate::page::page;
use crate::{LivePage, Options};
use kobo_dom::NodeId;
use std::time::Duration;

struct Nothing;
impl Net for Nothing {
    fn start(&mut self, _: u64, _: Request) {}
    fn cancel(&mut self, _: u64) {}
    fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
        None
    }
    fn busy(&self) -> bool {
        false
    }
}
fn page_at(url: &str, options: Options, body: &str) -> LivePage {
    let mut p = LivePage::new(url, options, Box::new(Nothing));
    p.read(&format!("<!doctype html><body>{body}"));
    p.end();
    p.run(Duration::from_millis(100));
    p
}
fn page_with(body: &str) -> LivePage {
    page_at("https://example.com/a/", Options::default(), body)
}
fn node(p: &mut LivePage, id: &str) -> NodeId {
    let p = p.page();
    p.dom.by_id(p.doc(), &id.into()).expect("it is in the page")
}
fn tap(p: &mut LivePage, id: &str) {
    let n = node(p, id);
    p.act(|vm| crate::ui::tap(vm, n, (1.0, 1.0)));
    p.run(Duration::from_millis(100));
}
fn says(p: &mut LivePage, script: &str) -> String {
    p.eval(script).unwrap_or_else(|e| format!("{e:?}"))
}
fn gone_to(p: &mut LivePage) -> Vec<crate::ask::Navigation> {
    let asks = p.asks().into_iter();
    asks.filter_map(|a| match a {
        Ask::Go(to) => Some(to),
        _ => None,
    })
    .collect()
}

#[test]
fn a_form_hands_over_what_was_filled_in_with_the_button_that_sent_it() {
    let fields = "<input name=q value='a b'><input type=checkbox name=c checked>
        <input name=off disabled value=x><select name=s><option>1<option selected>2</select>
        <textarea name=t>x\ny</textarea><button id=go name=by value=me>Go</button>";
    let mut p = page_with(&format!("<form action='/find?old'>{fields}</form>"));
    tap(&mut p, "go");
    let to = gone_to(&mut p);
    let url = "https://example.com/find?q=a+b&c=on&s=2&t=x%0D%0Ay&by=me";
    assert_eq!((to.len(), &*to[0].url, &*to[0].method), (1, url, "GET"));

    let mut p = page_with(&format!("<form action=/find method=post>{fields}</form>"));
    tap(&mut p, "go");
    let to = &gone_to(&mut p)[0];
    assert_eq!(
        (&*to.url, &*to.method),
        ("https://example.com/find", "POST")
    );
    assert_eq!(**to.body, *b"q=a+b&c=on&s=2&t=x%0D%0Ay&by=me");
    let kind = "application/x-www-form-urlencoded";
    assert_eq!(to.content_type.as_deref(), Some(kind));
}

#[test]
fn a_form_with_a_mistake_in_it_goes_nowhere_and_shows_the_field() {
    let mut p = page_with("<form><input id=f name=q required><button id=go>Go</button></form>");
    tap(&mut p, "go");
    let asks = p.asks();
    assert!(!asks.iter().any(|a| matches!(a, Ask::Go(_))), "{asks:?}");
    assert_eq!(says(&mut p, "document.activeElement.id"), "f");
}

#[test]
fn going_back_closes_what_opened_last_and_nothing_when_all_is_closed() {
    let mut p = page_with(
        "<p id=t>text</p><dialog id=d>one<div id=o popover>two</div></dialog>
        <script>t.onclick = () => { d.showModal(); o.showPopover() }</script>",
    );
    tap(&mut p, "t");
    let open = "[d.open, o.matches(':popover-open')].join()";
    assert_eq!(says(&mut p, open), "true,true");
    let back = |p: &mut LivePage| p.act(crate::closing::close_last);
    assert_eq!(back(&mut p), Some(true));
    assert_eq!(says(&mut p, open), "true,false");
    assert_eq!(back(&mut p), Some(true));
    assert_eq!(says(&mut p, open), "false,false");
    assert_eq!(back(&mut p), Some(false));
}

#[test]
fn what_a_script_draws_itself_can_be_closed_by_going_back() {
    let mut p = page_with(
        "<script>var said = []; var make = name => {
            const w = new CloseWatcher();
            w.oncancel = e => { said.push(name + (e.cancelable ? ' asked' : ' told')); e.preventDefault() };
            w.onclose = () => said.push(name + ' closed');
        }; make('menu')</script><p id=t>text</p>",
    );
    let back = |p: &mut LivePage| p.act(crate::closing::close_last);
    // Nobody has touched the page, so it is not asked whether it wants to.
    assert_eq!(back(&mut p), Some(true));
    assert_eq!(says(&mut p, "said.join()"), "menu told,menu closed");
    assert_eq!(back(&mut p), Some(false));
    // It may refuse once after a touch, and not again.
    tap(&mut p, "t");
    says(&mut p, "said = []; make('page'); 0");
    assert_eq!(back(&mut p), Some(true));
    assert_eq!(says(&mut p, "said.join()"), "page asked");
    assert_eq!(back(&mut p), Some(true));
    assert_eq!(
        says(&mut p, "said.join()"),
        "page asked,page told,page closed"
    );
}

#[test]
fn a_page_cannot_open_so_many_things_that_nobody_gets_out() {
    let mut p = page_with(
        "<script>var gone = 0; for (let i = 0; i < 50; i++)
            new CloseWatcher().onclose = () => gone++;</script>",
    );
    let back = |p: &mut LivePage| p.act(crate::closing::close_last);
    assert_eq!(back(&mut p), Some(true));
    assert_eq!(says(&mut p, "gone"), "50");
}

#[test]
fn a_tap_beside_a_popover_closes_it_and_one_inside_does_not() {
    let mut p = page_with(
        "<p id=out>out</p><div id=o popover><p id=in>in</p></div><script>o.showPopover()</script>",
    );
    let open = "o.matches(':popover-open')";
    tap(&mut p, "in");
    assert_eq!(says(&mut p, open), "true");
    tap(&mut p, "out");
    assert_eq!(says(&mut p, open), "false");
}

#[test]
fn a_page_opened_at_a_place_shows_it_even_inside_closed_details() {
    let mut p = page_at(
        "https://example.com/#here",
        Options::default(),
        "<details id=d><summary>more</summary><p id=here>text</p></details>",
    );
    let here = node(&mut p, "here");
    assert_eq!(says(&mut p, "d.open"), "true");
    assert!(p.asks().contains(&Ask::Show(here)));
}

#[test]
fn a_page_that_wants_to_be_elsewhere_is_taken_there_once() {
    let metas =
        "<meta http-equiv=refresh content='0; url=b'><meta http-equiv=refresh content='0; url=c'>";
    let to = gone_to(&mut page_with(metas));
    assert_eq!(to.len(), 1);
    assert_eq!(to[0].url, "https://example.com/a/b");
    assert!(to[0].replace);
    // What the server says comes first.
    let options = Options {
        headers: vec![("Refresh".into(), "0;url=/d".into())],
        ..Options::default()
    };
    let to = gone_to(&mut page_at("https://example.com/a/", options, metas));
    assert_eq!(to[0].url, "https://example.com/d");
}

#[test]
fn text_is_read_as_the_styles_show_it() {
    let mut p = page_with(
        "<style>.up { text-transform: uppercase } .no { display: none } i { display: block }</style>
        <div id=t>a <b class=up>b</b><span class=no>c</span><i>d</i>
        <details><summary>e</summary>f</details></div>",
    );
    let read = says(&mut p, "t.innerText.replaceAll('\\n', '|')");
    assert_eq!(read, "a B|d|e");
}

#[test]
fn a_transcript_can_be_read_from_the_tracks_of_a_player() {
    let file =
        "WEBVTT%0A%0A00:01.000 --> 00:02.000%0Atwo%0A%0A00:00.000 --> 00:01.000%0A<b>one</b>";
    let mut p = page_with(&format!(
        "<video id=v><track kind=captions src='data:text/vtt,{file}'></video>
        <script>v.textTracks[0].mode = 'hidden'</script>"
    ));
    let read = "Array.from(v.textTracks[0].cues, c => c.getCueAsHTML().textContent).join()";
    assert_eq!(says(&mut p, read), "one,two");
}

#[test]
fn elements_with_names_are_found_on_the_window_the_document_and_the_form() {
    let mut p = page_with(
        "<form name=f><input name=x id=y></form><img name=pic><script>var kept = 1</script>
        <p id=kept></p>",
    );
    let read = "[f === document.f, f.x === y, document.pic.localName, kept].join()";
    assert_eq!(says(&mut p, read), "true,true,img,1");
}

/// Nothing may take longer than the page is long.
#[test]
fn a_long_page_is_read_as_text_in_one_go() {
    let mut p = page_with("<div id=t></div>");
    p.act(|vm| {
        let p = page(vm);
        let t = p.dom.by_id(p.doc(), &"t".into()).expect("it is there");
        let doc = p.doc();
        for i in 0..20_000 {
            let e = p.dom.make_element(doc, kobo_dom::tree::html_name("p"));
            let text = p.dom.make_text(doc, i.to_string().as_str().into());
            p.dom.append(text, e);
            p.dom.append(e, t);
        }
        crate::changes::settle(vm)
    });
    assert_eq!(says(&mut p, "t.innerText.split('\\n\\n').length"), "20000");
}

/// What a script answers, which has to come in a time that only work growing
/// with the square of its size would miss.
fn soon(p: &mut LivePage, script: &str) -> String {
    let start = std::time::Instant::now();
    let said = says(p, script);
    assert!(start.elapsed().as_secs() < 10, "{script}");
    said
}
#[test]
fn an_element_with_very_many_attributes_is_filled_and_asked_in_seconds() {
    let mut p = page_with("<p id=p>x</p><style>[a5] { color: red }</style>");
    let set = "const p = document.getElementById('p'), n = 20000;
        for (let i = 0; i < n; i++) p.setAttribute('a' + i, i);
        for (let i = 0; i < n; i++) p.setAttribute('A' + i, i + 1);
        p.attributes.length";
    assert_eq!(soon(&mut p, set), "20001");
    let ask = "let bad = 0; const all = p.attributes;
        for (let i = 0; i < n; i++) {
            if (p.getAttribute('a' + i) != i + 1 || p.hasAttribute('b' + i)) bad++;
            if (all.getNamedItem('a' + i) !== all[i + 1]) bad++;
            if (all['a' + i].value != i + 1 || all['b' + i]) bad++;
        }
        bad";
    assert_eq!(soon(&mut p, ask), "0");
    let names = "[Object.getOwnPropertyNames(all).length, p.getAttributeNames().length,
        p.isEqualNode(p.cloneNode(true)), p.matches('[a5=\"6\"]:not([a6=\"6\"])')] + ''";
    assert_eq!(soon(&mut p, names), "40002,20001,true,true");
    let take = "for (let i = n - 1; i >= 10; i--) p.removeAttribute('a' + i);
        [p.attributes.length, p.getAttribute('a9'), p.getAttribute('a10')] + ''";
    assert_eq!(soon(&mut p, take), "11,10,");
}
#[test]
fn an_element_with_very_many_classes_is_filled_and_asked_in_seconds() {
    let mut p = page_with("<p id=p class='x  y x'>x</p>");
    let add = "const p = document.getElementById('p'), l = p.classList, n = 5000;
        for (let i = 0; i < n; i++) if (!l.contains('c' + i)) l.add('c' + i);
        for (let i = 0; i < n; i++) l.add('c' + i);
        [l.length, l[0], l[2], l[n + 1], p.className.slice(0, 9)] + ''";
    assert_eq!(soon(&mut p, add), "5002,x,c0,c4999,x y c0 c1");
    let ask = "let bad = 0, seen = 0;
        for (const c of l) seen += c == l.item(seen);
        for (let i = 0; i < n; i++) {
            if (!l.contains('c' + i) || l.contains('d' + i) || l.contains('C' + i)) bad++;
            if (l[i + 2] != 'c' + i) bad++;
        }
        [bad, seen, p.matches([...l].map(c => '.' + c).join('')), p.matches('.c5.d'),
            document.getElementsByClassName(p.className).length] + ''";
    assert_eq!(soon(&mut p, ask), "0,5002,true,false,1");
    // Others may write the attribute in between.
    let change = "p.className += ' z'; const had = [l.contains('z'), l.length];
        p.setAttribute('class', p.className.replace('c7 ', 'c7a '));
        had.push(l.contains('c7'), l.contains('c7a'), l.replace('c8', 'c7a'), l.contains('c8'));
        l.remove('x', 'z');
        l.remove('c0');
        had.push(p.className == [...l].join(' '));
        l.remove(...[...l].filter(c => c.length > 3));
        had.push(l.length, l.toggle('c1'), l.toggle('c1'), l[l.length - 1]);
        had + ''";
    assert_eq!(
        soon(&mut p, change),
        "true,5003,false,true,true,false,true,99,false,true,c1"
    );
}
#[test]
fn very_many_tracks_come_in_the_order_of_the_page_and_go_again_soon() {
    crate::flow::tests::at_length(|| {
        let mut p = page_with("<video id=v><track id=a><b></b><track id=z></video>");
        let script = "
        const all = () => [...v.textTracks].map(t => t.id);
        z.insertAdjacentHTML('beforebegin', '<track default>'.repeat(10000) + '<track id=y>');
        v.prepend(document.createElement('track'));
        const ids = all();
        const seen = [ids.length, ids.indexOf('a'), ids.slice(-2), v.textTracks.length];
        v.innerHTML = '';
        seen.push(v.textTracks.length);
        seen.join()";
        assert_eq!(says(&mut p, script), "10004,1,y,z,10004,0");
    });
}

#[test]
fn a_pattern_of_addresses_finds_those_that_have_its_shape_and_what_is_in_its_place() {
    let mut p = page_with("<script>
        var p = new URLPattern('/books/:id{/:part}?', 'https://example.com');
        var find = u => { const r = p.exec(u); return r && JSON.stringify(r.pathname.groups) };</script>");
    for (address, found) in [
        ("https://example.com/books/12", r#"{"id":"12"}"#),
        (
            "https://example.com/books/12/b",
            r#"{"id":"12","part":"b"}"#,
        ),
        ("https://example.com/books/", "null"),
        ("https://example.org/books/12", "null"),
        ("no address", "null"),
    ] {
        assert_eq!(
            says(&mut p, &format!("find('{address}')")),
            found,
            "{address}"
        );
    }
    let wrong = "try { new URLPattern({ pathname: '/(' }) } catch (e) { e.name }";
    assert_eq!(says(&mut p, wrong), "TypeError");
    // An expression that tries everything ends with the time of the script.
    let long =
        "new URLPattern({ pathname: '/((?:a+)+)b' }).test({ pathname: '/' + 'a'.repeat(50) + 'cb' })";
    assert!(p.eval(long).is_err());
}

#[test]
fn a_page_may_write_to_the_clipboard_only_after_a_touch_and_never_read_it() {
    let mut p = page_with(
        "<p id=p>x</p><script>const said = []; const no = e => said.push(e.name); \
         const put = () => navigator.clipboard.write([new ClipboardItem({'text/plain': 'a'})]) \
           .then(() => said.push('put'), no); \
         put(); p.onclick = () => { put(); navigator.clipboard.readText().catch(no); \
           navigator.clipboard.read().catch(no) }</script>",
    );
    p.run(Duration::from_millis(50));
    tap(&mut p, "p");
    let said = p.eval("said.sort().join()").unwrap_or_default();
    assert_eq!(said, "NotAllowedError,NotAllowedError,NotAllowedError,put");
}
#[test]
fn a_page_hears_that_it_cannot_turn_the_screen_unless_it_asked_for_nonsense() {
    let mut p = page_with(
        "<script>const said = []; const o = screen.orientation; \
         Promise.allSettled([o.lock('any'), o.lock('up'), o.lock(), o.lock.call({}, 'any')]) \
           .then(all => said.push(...all.map(r => r.reason.name)))</script>",
    );
    p.run(Duration::from_millis(50));
    assert_eq!(
        says(&mut p, "said.join()"),
        "NotSupportedError,TypeError,TypeError,TypeError"
    );
}
#[test]
fn a_number_far_out_is_still_told_from_its_steps() {
    let mut p = page_with("<input id=n type=number step=0.1><input id=m type=number step=3 min=1>");
    let off = "[n, m].map((e, i) => { e.value = i ? '9007199254740993' : '0.30000000000000004'; \
         return e.validity.stepMismatch }).join()";
    assert_eq!(p.eval(off).as_deref(), Ok("true,true"));
    assert_eq!(
        p.eval("n.value = '1000000.3'; n.validity.stepMismatch")
            .as_deref(),
        Ok("false")
    );
}
#[test]
fn a_label_hands_the_focus_on() {
    let mut p = page_with("<label id=l>text<input id=i></label>");
    let to = "l.focus(); document.activeElement.id";
    assert_eq!(p.eval(to).as_deref(), Ok("i"));
}
#[test]
fn listeners_of_a_window_that_is_gone_stay_silent() {
    let mut p = page_with("<iframe id=f srcdoc='x'></iframe><p id=p>y</p>");
    p.run(Duration::from_millis(200));
    let script = "const w = f.contentWindow, there = w.document.createElement('p'); \
         let n = 0; there.onclick = () => n++; there.click(); f.remove(); there.click(); n";
    assert_eq!(p.eval(script).as_deref(), Ok("1"));
}
#[test]
fn a_fault_in_a_callback_is_told_to_the_window_the_callback_is_from() {
    let mut p = page_with("<iframe id=f srcdoc='x'></iframe><p id=p>y</p>");
    p.run(Duration::from_millis(200));
    let script = "const w = f.contentWindow; var here = 0; onerror = () => { here++ }; \
         w.eval('var there = 0; onerror = () => { there++; return true }'); \
         new MutationObserver(w.eval('() => { throw 1 }')).observe(p, { attributes: true }); \
         p.title = 'x'";
    p.eval(script).expect("the observer is made");
    p.run(Duration::from_millis(100));
    assert_eq!(p.eval("[here, w.there].join()").as_deref(), Ok("0,1"));
}
#[test]
fn a_sheet_that_is_moved_has_its_say_where_it_is_now() {
    let mut p = page_with(
        "<div id=d><style id=a>#p { color: red }</style><style id=b>#p { color: blue }</style>\
         </div><p id=p>x</p>",
    );
    let color = "getComputedStyle(p).color";
    assert_eq!(p.eval(color).as_deref(), Ok("rgb(0, 0, 255)"));
    p.eval("d.moveBefore(b, a)").expect("it moves");
    assert_eq!(p.eval(color).as_deref(), Ok("rgb(255, 0, 0)"));
}
#[test]
fn the_cursor_stays_within_what_is_left_of_a_text() {
    let mut p = page_with("<textarea id=t>one two</textarea>");
    let script = "t.setSelectionRange(5, 7); t.textContent = 'a longer text'; \
         [t.selectionStart, t.selectionEnd].join()";
    assert_eq!(p.eval(script).as_deref(), Ok("0,0"));
}

/// A page that is not safe lacks some of it, which is no reason for the rest
/// to be missed.
#[test]
fn all_that_a_window_has_can_be_read_on_a_page_that_is_safe_or_not() {
    for (address, has_keys) in [("https://a.test/", "true"), ("http://a.test/", "false")] {
        let net = Box::new(Nothing);
        let mut p = LivePage::new(address, Options::default(), net);
        p.read("<!DOCTYPE html><p>text</p>");
        p.end();
        while p.step(Duration::ZERO) == crate::Status::Busy {}
        let script = "let count = 0
            for (const from of [window, document, navigator, screen, crypto, performance])
                for (let o = from; o; o = Object.getPrototypeOf(o))
                    for (const k of Object.getOwnPropertyNames(o))
                        try { from[k]; count++ } catch {}
            [count > 900, screen.width > 0, !!crypto.subtle].join()";
        assert_eq!(p.eval(script), Ok(format!("true,true,{has_keys}")));
    }
}

#[test]
fn what_is_shown_in_a_slot_keeps_the_focus_when_the_slot_is_put_elsewhere() {
    let mut p = page_with("<div id=host><div slot=b><input id=field></div></div>");
    let script = "const root = host.attachShadow({mode: 'open'});
        root.innerHTML = '<p>A</p><div><slot name=b></slot></div>';
        field.focus(); root.insertBefore(root.lastChild, root.firstChild);
        document.activeElement.id";
    assert_eq!(p.eval(script), Ok("field".into()));
}
/// Types into the field that has the focus, a key after the other.
fn write(p: &mut LivePage, keys: &str) {
    for c in keys.chars() {
        let key = match c {
            '<' => crate::typing::Key::named("ArrowLeft"),
            c => crate::typing::Key::letter(c),
        };
        p.act(|vm| crate::typing::press(vm, &key, false));
    }
}
#[test]
fn a_number_that_is_written_loosely_is_still_the_number_that_it_means() {
    let told = |keys: &str| {
        let mut p = page_with("<input id=n type=number>");
        says(&mut p, "n.focus()");
        write(&mut p, keys);
        says(&mut p, "n.value + ' ' + n.validity.badInput")
    };
    assert_eq!(told("1."), "1 false");
    assert_eq!(told("+1e+1"), "1e+1 false");
    assert_eq!(told("1.e"), " true");
    assert_eq!(told("-"), " true");
    // A power has one sign at the most.
    assert_eq!(told("1e+1<<-"), "1e+1 false");
}
#[test]
fn all_of_an_address_is_marked_as_it_was_typed() {
    let mut p = page_with("<input id=n type=email>");
    says(&mut p, "n.focus()");
    write(&mut p, " a@b ");
    let script = "n.select(); n.value + '|' + getSelection()";
    assert_eq!(says(&mut p, script), "a@b| a@b ");
}
