//! Tests of nodes, ranges, the selection, XPath and errors as scripts see them,
//! for what the shared test suite cannot reach here or does not cover.

use crate::net::{Arrival, Net, Request};
use crate::{LivePage, Options};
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
/// What a script gives on a page with this body.
fn asked(body: &str, script: &str) -> String {
    let mut p = LivePage::new(
        "https://example.com/",
        Options::default(),
        Box::new(Nothing),
    );
    p.read(&format!("<!doctype html><body>{body}"));
    p.end();
    p.run(Duration::from_millis(50));
    p.eval(script).unwrap_or_else(|e| format!("{e:?}"))
}

#[test]
fn a_script_can_ask_for_nodes_by_xpath() {
    let body = "<p id=a>one</p><p id=b class=x>two</p><p id=c class=x>three</p>";
    let script = "(() => {
        const all = document.evaluate('//p[@class=\"x\"]', document, null, 7, null);
        const ids = [];
        for (let i = 0; i < all.snapshotLength; i++) ids.push(all.snapshotItem(i).id);
        const first = document.evaluate('//p[2]/@id', document, null, XPathResult.FIRST_ORDERED_NODE_TYPE);
        const count = document.evaluate('count(//p)', document);
        return [ids, first.singleNodeValue.value, first.singleNodeValue === b.attributes[0], count.numberValue].join(' ');
    })()";
    assert_eq!(asked(body, script), "b,c b true 3");
}

#[test]
fn an_xpath_iterator_is_of_no_use_once_the_page_has_changed() {
    let script = "(() => {
        const all = document.evaluate('//p', document, null, 4);
        const first = all.iterateNext().id;
        a.remove();
        try { all.iterateNext(); } catch (e) { return first + ' ' + e.name + ' ' + all.invalidIteratorState; }
    })()";
    assert_eq!(
        asked("<p id=a></p><p id=b></p>", script),
        "a InvalidStateError true"
    );
}

#[test]
fn a_resolver_says_what_a_prefix_stands_for_and_one_is_needed() {
    let script = "(() => {
        const svg = 'http://www.w3.org/2000/svg';
        const found = document.evaluate('//s:g/@id', document, () => svg, 2).stringValue;
        try { document.evaluate('//s:g', document); } catch (e) { return found + ' ' + e.name; }
    })()";
    assert_eq!(asked("<svg><g id=x /></svg>", script), "x NamespaceError");
}

#[test]
fn the_caret_can_be_moved_by_letters_words_and_paragraphs() {
    let script = "(() => {
        const s = getSelection(), out = [];
        const now = () => out.push(s.focusNode.data.slice(0, 3) + s.focusOffset);
        s.collapse(a.firstChild, 0);
        for (const how of ['character', 'word', 'lineboundary', 'character', 'documentboundary']) {
            s.modify('move', 'forward', how);
            now();
        }
        s.modify('extend', 'backward', 'word');
        now();
        return out.join(' ') + ' ' + s;
    })()";
    let body = "<p id=a>one two</p>\n<script>1</script><p>three four</p>\n";
    assert_eq!(asked(body, script), "one1 one3 one7 thr0 thr10 thr6 four");
}

#[test]
fn a_selection_put_into_something_to_write_in_takes_the_focus_along() {
    let script = "getSelection().collapse(a.firstChild, 1); document.activeElement.id";
    assert_eq!(asked("<div id=a contenteditable>text</div>", script), "a");
}

#[test]
fn an_error_for_too_much_says_how_much_there_may_be() {
    let script = "(() => {
        const e = new QuotaExceededError('full', { quota: 5, requested: 7.5 });
        return [e instanceof DOMException, e.name, e.code, e.quota, e.requested].join(' ');
    })()";
    assert_eq!(asked("", script), "true QuotaExceededError 22 5 7.5");
}

#[test]
fn a_range_puts_what_it_surrounds_into_the_new_parent() {
    let script = "(() => {
        const r = document.createRange();
        r.setStart(a.firstChild, 1);
        r.setEnd(a.lastChild, 2);
        r.surroundContents(document.createElement('u'));
        return a.innerHTML + ' ' + r;
    })()";
    assert_eq!(
        asked("<p id=a>one<b>two</b>three</p>", script),
        "o<u>ne<b>two</b>th</u>ree netwoth"
    );
}

#[test]
fn the_class_lists_of_elements_that_are_gone_make_room_for_others() {
    let mut p = LivePage::new(
        "https://example.com/",
        Options::default(),
        Box::new(Nothing),
    );
    p.read("<!doctype html><body>");
    p.end();
    for _ in 0..40 {
        p.eval("for (let i = 0; i < 5000; i++) document.createElement('b').classList.add('x'); 1")
            .expect("it runs");
        p.run(Duration::from_millis(5));
    }
    let lists = p.page().token_lists.len();
    assert!(lists < 100_000, "{lists} lists are kept");
}

#[test]
fn a_namespace_declared_in_a_page_is_an_attribute_without_a_prefix() {
    let body = "<svg xmlns='http://www.w3.org/2000/svg' xlink:href='#a'></svg>";
    let script = "[...document.querySelector('svg').attributes].map(a => a.name).join()";
    assert_eq!(asked(body, script), "xmlns,xlink:href");
}

#[test]
fn a_mark_of_the_byte_order_is_a_letter_in_text_and_nothing_at_the_start_of_a_file() {
    let script = "(() => {
        const text = '\\uFEFFone', list = [];
        list.push(new DOMParser().parseFromString(text, 'text/html').body.textContent);
        const i = document.createElement('i');
        i.innerHTML = text;
        list.push(i.textContent, document.createRange().createContextualFragment(text).textContent);
        const other = document.implementation.createHTMLDocument('');
        other.open();
        other.write(text);
        other.close();
        list.push(other.body.textContent);
        return list.map(t => t.length).join();
    })()";
    assert_eq!(asked("", script), "4,4,4,4");
    let mut p = LivePage::new(
        "https://example.com/",
        Options::default(),
        Box::new(Nothing),
    );
    p.read_bytes("\u{FEFF}one<p>two".as_bytes());
    p.read_bytes("\u{FEFF}three".as_bytes());
    p.end();
    p.run(Duration::from_millis(50));
    assert_eq!(
        p.eval("document.body.textContent").expect("it runs"),
        "onetwo\u{FEFF}three"
    );
}

#[test]
fn a_place_that_reads_names_of_lists_sees_what_comes_and_goes() {
    let body = "<p>a<p>b";
    let script = "(() => {
        const list = document.getElementsByTagName('p'), out = [];
        const read = l => { const x = l.foo; return x && x.localName || typeof x; };
        const count = l => l.length;
        const say = () => { for (let i = 0; i < 40; i++) read(list), count(list);
            out.push(read(list) + count(list)); };
        say();
        list[1].id = 'foo'; say();
        list[0].remove(); say();
        HTMLCollection.prototype.foo = 1; say();
        delete HTMLCollection.prototype.foo; say();
        list[0].id = ''; say();
        return out.join() + ' ' + [list[0] !== undefined, list[1], 1 in list];
    })()";
    let want = "undefined2,p2,p1,number1,p1,undefined1 true,,false";
    assert_eq!(asked(body, script), want);
}

#[test]
fn the_same_place_reads_lists_and_what_only_looks_like_one() {
    let script = "(() => {
        const all = [document.querySelectorAll('p'), Object.create(NodeList.prototype),
            document.body.classList, [1, 2, 3], 'four', { length: 5 }];
        const read = l => { try { return l.length } catch (e) { return e.name } };
        let out;
        for (let i = 0; i < 40; i++) out = all.map(read);
        return out.join();
    })()";
    assert_eq!(asked("<p>a<p>b", script), "2,TypeError,0,3,4,5");
}

#[test]
fn methods_of_arrays_work_on_lists_of_nodes() {
    let script = "(() => {
        const list = document.querySelectorAll('p'), a = Array.prototype;
        return [a.indexOf.call(list, list[1]), a.indexOf.call(list, 1),
            a.map.call(list, p => p.textContent).join(''), a.slice.call(list, 1).length,
            a.includes.call(list, list[0])].join();
    })()";
    assert_eq!(asked("<p>a<p>b", script), "1,-1,ab,1,true");
}

#[test]
fn internals_keep_their_target_only_while_reachable() {
    let mut p = LivePage::new(
        "https://example.com/",
        Options::default(),
        Box::new(Nothing),
    );
    p.read("<!doctype html><body>");
    p.end();
    p.eval(
        "customElements.define('x-foo', class extends HTMLElement {});
        function make() {
            const e = document.createElement('x-foo');
            e.attachShadow({ mode: 'open' });
            return e.attachInternals();
        }
        var held = make();
        held.states.add('alive');
        for (let i = 0; i < 200; ++i) make();
        1",
    )
    .expect("internals");
    p.vm.collect_garbage();
    assert_eq!(
        p.eval("held.shadowRoot.host.shadowRoot === held.shadowRoot && held.states.has('alive')")
            .unwrap(),
        "true"
    );
    assert_eq!(
        p.eval(
            "(() => {
        try { held.shadowRoot.host.attachInternals(); }
        catch (e) { return e.name; }
    })()"
        )
        .unwrap(),
        "NotSupportedError"
    );
    let dom = &p.page().dom;
    let live = (1..dom.table_len() as u32)
        .filter(|&i| !dom.is_free(i))
        .count();
    assert!(live < 50, "{live} nodes still alive");
}

#[test]
fn option_length_rejects_excess_growth_and_allows_truncation() {
    let script = "(() => {
        const a = document.querySelector('select').options;
        a.length = -1;
        a.length = 100001;
        const initial = a.length;
        a.length = 20;
        const last = a[19];
        a.length = 1;
        return [initial, a.length, last.parentNode, a[0].text].join();
    })()";
    assert_eq!(
        asked("<select><option>A<option>B</select>", script),
        "2,1,,A"
    );
}

#[test]
fn detached_radios_join_a_group_when_they_get_a_form_owner() {
    let script = "(() => {
        const f = document.createElement('form'), d = document.createElement('div');
        const markup = '<input type=radio name=r checked><input type=radio name=r checked>';
        d.innerHTML = markup;
        const state = p => Array.from(p.children, n => Number(n.checked)).join('');
        const apart = state(d);
        while (d.firstChild) f.appendChild(d.firstChild);
        const together = state(f);
        f.innerHTML = markup;
        return [apart, together, state(f)].join();
    })()";
    assert_eq!(asked("", script), "11,01,01");
}

#[test]
fn blurring_a_delegating_host_leaves_its_slotted_child_focused() {
    let script = "(() => {
        const root = host.attachShadow({mode: 'open', delegatesFocus: true});
        root.innerHTML = '<input><slot></slot>';
        root.firstChild.focus();
        host.blur();
        const first = root.activeElement;
        light.focus();
        host.blur();
        return first === null && document.activeElement === light;
    })()";
    assert_eq!(asked("<div id=host><input id=light></div>", script), "true");
}

#[test]
fn shadow_markup_takes_the_registry_of_the_root() {
    let script = "(() => {
        const log = [], registry = new CustomElementRegistry();
        const root = host.attachShadow({mode: 'open', customElementRegistry: registry});
        root.innerHTML = '<x-unit id=a></x-unit><x-unit id=b></x-unit>';
        registry.define('x-unit', class extends HTMLElement {
            constructor() { super(); log.push(this.id); }
        });
        return log.join();
    })()";
    assert_eq!(
        asked("<div id=host></div><x-unit id=c></x-unit>", script),
        "a,b"
    );
}

#[test]
fn array_search_on_a_static_node_list_honours_a_replaced_length() {
    let script = "(() => {
        const list = document.querySelectorAll('p'), target = list[1];
        const find = () => Array.prototype.indexOf.call(list, target);
        const before = find();
        Object.defineProperty(list, 'length', { configurable: true, get() { return 1; } });
        const after = find();
        delete list.length;
        return [before, after, find()].join();
    })()";
    assert_eq!(asked("<p>a<p>b", script), "1,-1,1");
}

#[test]
fn indexed_list_search_falls_back_for_missing_indices_and_changed_prototypes() {
    let script = "(() => {
        const list = document.querySelectorAll('p'), target = list[1];
        const {indexOf, lastIndexOf, includes} = Array.prototype;
        const find = () => indexOf.call(list, target);
        const at = i => list[i];
        let gets = 0, lengths = 0, good = true;
        for (let i = 0; i < 100; ++i)
            good = good && at(1) === target && find() === 1;
        Object.setPrototypeOf(list, {
            get length() { ++lengths; return 1; },
            get 2() { ++gets; return target; }
        });
        const short = find();
        Object.defineProperty(list, 'length', { value: 3 });
        return [good, short, lengths, indexOf.call(list, target, 2),
                lastIndexOf.call(list, target), includes.call(list, target, -1),
                at(2) === target, gets].join();
    })()";
    assert_eq!(asked("<p>a<p>b", script), "true,-1,1,2,2,true,true,4");
}

#[test]
fn indexed_list_search_rechecks_a_live_collection_after_coercion() {
    let script = "(() => {
        const list = document.body.children, first = list[0], second = list[1];
        const {indexOf, lastIndexOf, includes} = Array.prototype;
        const move = { valueOf() { first.remove(); return 0; } };
        return [indexOf.call(list, second), lastIndexOf.call(list, first),
                includes.call(list, second, 1), indexOf.call(list, second, move),
                list[0] === second, includes.call(list, first)].join();
    })()";
    assert_eq!(asked("<p>a<p>b", script), "1,0,true,0,true,false");
}

#[test]
fn location_search_uses_utf8_even_in_a_legacy_document() {
    for (script, query) in [
        ("location.href = '?ÿ'", "%FF"),
        ("location.search = '?ÿ'", "%C3%BF"),
        ("location.search = 'ÿ'", "%C3%BF"),
    ] {
        let mut p = LivePage::new(
            "https://example.com/",
            Options::default(),
            Box::new(Nothing),
        );
        p.read("<!doctype html><body>");
        p.end();
        let doc = p.page().doc();
        p.page().dom.document_mut(doc).unwrap().charset = "windows-1252".into();
        p.eval(script).unwrap();
        let expected = format!("https://example.com/?{query}");
        assert!(p
            .asks()
            .iter()
            .any(|a| matches!(a, crate::ask::Ask::Go(nav) if nav.url == expected)));
    }
}

#[test]
fn iso_2022_jp_escapes_controls_only_in_the_query() {
    let mut p = LivePage::new(
        "https://example.com/",
        Options::default(),
        Box::new(Nothing),
    );
    p.read("<!doctype html><a id=a href='?&#14;A#&#14;A'>test</a>");
    p.end();
    let doc = p.page().doc();
    p.page().dom.document_mut(doc).unwrap().charset = "ISO-2022-JP".into();
    assert_eq!(
        p.eval("a.search + a.hash").unwrap(),
        "?%26%2365533%3BA#%0EA"
    );
}

#[test]
fn byte_streams_reject_nontransferable_views_without_detaching_them() {
    check_byte_stream_buffer("new ArrayBuffer(1).transferToImmutable()", 1);
}

#[cfg(all(feature = "wasm-memory", not(feature = "wasm")))]
#[test]
fn wasm_memory_byte_streams_reject_nontransferable_views() {
    check_byte_stream_buffer("new WebAssembly.Memory({initial:1}).buffer", 65536);
}

fn check_byte_stream_buffer(source: &str, size: usize) {
    let mut p = LivePage::new(
        "https://example.com/",
        Options::default(),
        Box::new(Nothing),
    );
    p.read("<!doctype html><body>");
    p.end();
    p.eval(&format!("var buf = {source}; 1")).unwrap();
    p.eval(
        "var errors = [], pulled = false;
        const view = new Uint8Array(buf, 0, 1);
        const reader = new ReadableStream({
            type:'bytes', pull() { pulled = true; }
        }).getReader({mode:'byob'});
        const fail = e => errors.push(e.name);
        reader.read(view).catch(fail);
        reader.read(view, {min:1}).catch(fail);
        let controller;
        new ReadableStream({type:'bytes', start(c) { controller=c; }});
        try { controller.enqueue(view); } catch (e) { fail(e); }
        const r = new ReadableStream({
            type:'bytes', pull(c) {
                try { c.byobRequest.respondWithNewView(view); } catch (e) { fail(e); }
            }
        }).getReader({mode:'byob'});
        r.read(new Uint8Array(new ArrayBuffer(buf.byteLength), 0, 1));
        1",
    )
    .unwrap();
    p.run(Duration::from_millis(50));
    assert_eq!(
        p.eval("[...errors, pulled, buf.byteLength].join()")
            .unwrap(),
        format!("TypeError,TypeError,TypeError,TypeError,false,{size}")
    );
}

#[cfg(not(any(feature = "wasm-memory", feature = "wasm")))]
#[test]
fn wasm_memory_is_not_advertised_on_ordinary_pages() {
    assert_eq!(asked("", "typeof WebAssembly"), "undefined");
}
