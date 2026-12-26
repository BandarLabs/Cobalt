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
