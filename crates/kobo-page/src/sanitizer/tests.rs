use super::{Config, Raw, Rules};
use crate::frame_tests::shown_with;
use crate::{LivePage, Options};
use kobo_dom::stream::Filter;
use kobo_dom::tree::html_name;
use kobo_dom::{Attribute, LocalName, QualName, Text};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// What a function of the page throws, or what it gives.
const TRY: &str = "var tried = f => { try { return String(f()); } catch (e) { return e.name; } };";

fn page() -> LivePage {
    let body = format!("<div id=a></div><script>{TRY}</script>");
    shown_with(Options::default(), &body, "").0
}
fn settle(p: &mut LivePage) {
    for _ in 0..10 {
        p.run(Duration::from_millis(50));
    }
}
/// The last thing that a script gives, as text.
fn value(p: &mut LivePage, source: &str) -> String {
    let got = p.eval(&format!("String((0, eval)({source:?}))"));
    got.expect("runs").trim_matches('"').to_string()
}
/// What becomes of some markup with a sanitizer, once by a safe method and
/// once by an unsafe one.
fn cleaned(p: &mut LivePage, markup: &str, sanitizer: &str) -> [String; 2] {
    ["setHTML", "setHTMLUnsafe"].map(|method| {
        let by = format!("a.{method}(`{markup}`, {{sanitizer: {sanitizer}}}); a.innerHTML");
        value(p, &by)
    })
}

#[test]
fn whatever_the_engine_makes_a_handler_of_is_taken_out() {
    let mut c = Config::new(Raw::default(), true).expect("says nothing wrong");
    c.remove_unsafe();
    let rules = Rules(Rc::new(c));
    let lets = |name: &str| {
        let name = QualName::new(None, "".into(), LocalName::from(name));
        let value = Text::from("x");
        rules.attribute(
            &html_name("p"),
            &Attribute {
                name,
                value,
                node: None,
            },
        )
    };
    let all = crate::handler::GLOBAL.iter().chain(crate::handler::WINDOW);
    for name in all {
        assert!(!lets(name), "{name}");
    }
    assert!(lets("class"));
}

#[test]
fn no_safe_method_lets_a_script_through_whatever_it_is_told() {
    let mut p = page();
    p.eval(
        r##"var ran = [], bad = `<script>ran.push(1)</script><img src=x.png onerror="ran.push(2)">
        <svg><script>ran.push(3)</script><a href="javascript:ran.push(4)"><text>x</text></a>
        <a><set attributeName="href" to="javascript:ran.push(5)"/></a><use href="#a"/></svg>
        <a href=" java&#10;script:ran.push(6)">x</a><iframe srcdoc="<script>parent.ran.push(7)</script>"></iframe>
        <form action="JavaScript:ran.push(8)"><button formaction="javascript:ran.push(9)">x</button></form>
        <math href="javascript:ran.push(10)"><mi>x</mi></math><base href="https://other.example/">
        <template><script>ran.push(11)</script><p onclick="ran.push(12)"></template>
        <p><template shadowrootmode=open><script>ran.push(13)</script></template></p>`;
        var all = [], names = ['script', 'iframe', 'base', 'template', 'form', 'button', 'a', 'img', 'p',
            ...['script', 'svg', 'a', 'set', 'use'].map(name => ({name, namespace: 'http://www.w3.org/2000/svg'})),
            {name: 'math', namespace: 'http://www.w3.org/1998/Math/MathML'}];
        var attributes = ['onerror', 'onclick', 'href', 'srcdoc', 'action', 'formaction', 'shadowrootmode',
            'attributeName', 'to', 'src'];
        var sanitizers = [undefined, 'default', {}, null, {removeElements: []}, {javascriptURLs: true},
            {elements: names, attributes, javascriptURLs: true}, {elements: names},
            {replaceWithChildrenElements: ['div', 'template'], removeAttributes: [], javascriptURLs: true},
            new Sanitizer({elements: names, attributes, javascriptURLs: true})];
        for (const sanitizer of sanitizers) {
            const e = document.createElement('div');
            document.body.append(e);
            e.setHTML(bad, {sanitizer, runScripts: true});
            all.push(e);
            const beside = e.cloneNode();
            e.append(beside);
            beside.beforeHTML(bad, {sanitizer});
            const root = document.createElement('div').attachShadow({mode: 'open'});
            e.append(root.host);
            root.setHTML(bad, {sanitizer});
            all.push(root, Document.parseHTML(bad, {sanitizer}));
            const w = beside.streamHTML({sanitizer}).getWriter();
            for (const c of bad) w.write(c);
            w.close();
        }"##,
    )
    .expect("runs");
    settle(&mut p);
    p.eval(
        r#"function wrong(root) {
            for (const e of root.querySelectorAll('*')) {
                if (/^(script|iframe|base|use)$/i.test(e.localName)) return e.localName;
                for (const at of e.attributes)
                    if (/^on/i.test(at.name) || /^\s*java\s*script:/i.test(at.value) && at.name != 'to'
                        || at.name == 'attributeName') return at.name;
                const inner = e.content || e.shadowRoot;
                if (inner && wrong(inner)) return wrong(inner);
            }
            return '';
        }
        document.querySelectorAll('a, button').forEach(e => e.dispatchEvent(new MouseEvent('click')));"#,
    )
    .expect("runs");
    settle(&mut p);
    assert_eq!(value(&mut p, "all.map(wrong).join('')"), "");
    assert_eq!(value(&mut p, "ran"), "");
    assert_eq!(value(&mut p, "all[0].querySelector('a').localName"), "a");
    // The same markup does run where nobody has promised anything.
    p.eval("a.setHTMLUnsafe(bad, {runScripts: true}); a.querySelectorAll('a')[2].click()")
        .expect("runs");
    settle(&mut p);
    let ran = value(&mut p, "ran");
    assert!(ran.contains('1') && ran.contains('6'), "{ran}");
}

#[test]
fn a_script_address_is_known_however_it_is_written() {
    let yes = ["javascript:x", " \u{1}\tJAVA\nSCRIPT\r:x", "javascript\t:"];
    let no = [
        "",
        "javascript",
        "java script:x",
        "x:javascript:",
        "/javascript:",
    ];
    assert!(yes.iter().all(|t| super::is_script_url(&Text::from(*t))));
    assert!(!no.iter().any(|t| super::is_script_url(&Text::from(*t))));
}

#[test]
fn a_config_that_contradicts_itself_is_refused() {
    let mut p = page();
    for bad in [
        "{elements: ['a'], removeElements: ['b']}",
        "{attributes: [], removeAttributes: []}",
        "{processingInstructions: [], removeProcessingInstructions: []}",
        "{elements: ['a', {name: 'a'}]}",
        "{removeAttributes: ['id', {name: 'id', namespace: ''}]}",
        "{elements: ['a'], replaceWithChildrenElements: ['a']}",
        "{replaceWithChildrenElements: ['html']}",
        "{attributes: ['id'], elements: [{name: 'a', attributes: ['id']}]}",
        "{attributes: ['id'], elements: [{name: 'a', removeAttributes: ['class']}]}",
        "{removeAttributes: [], elements: [{name: 'a', attributes: [], removeAttributes: []}]}",
        "{attributes: ['data-x'], dataAttributes: true}",
        "{removeAttributes: [], dataAttributes: true}",
        "{elements: [{}]}",
        "'usual'",
    ] {
        for by in [
            format!("new Sanitizer({bad})"),
            format!("a.setHTML('', {{sanitizer: {bad}}})"),
            format!("Document.parseHTMLUnsafe('', {{sanitizer: {bad}}})"),
        ] {
            assert_eq!(
                value(&mut p, &format!("tried(() => {by})")),
                "TypeError",
                "{by}"
            );
        }
    }
}

#[test]
fn what_a_config_does_not_speak_of_depends_on_who_asks() {
    let mut p = page();
    let markup = "<b data-x=1 id=y>1</b><!--c--><u><i>2</i></u>";
    let both = cleaned(
        &mut p,
        markup,
        "{attributes: ['id'], replaceWithChildrenElements: ['u']}",
    );
    let all = "<b data-x=\"1\" id=\"y\">1</b><!--c--><i>2</i>";
    assert_eq!(both, ["<b id=\"y\">1</b><i>2</i>", all]);
}

#[test]
fn elements_that_go_leave_their_children_where_the_parser_would_have_put_them() {
    let mut p = page();
    // The parser moves these about after it has made them, and copies some.
    for (markup, sanitizer, want) in [
        (
            "<b><i><div>x</b></div>y",
            "{replaceWithChildrenElements: ['i']}",
            "<b></b><div><b>x</b></div>y",
        ),
        (
            "<b><i><p>foo</b>bar</i>",
            "{removeElements: ['p']}",
            "<b><i></i></b><i></i>",
        ),
        (
            "<table><u><tr><td>1</td></tr>2</u></table>",
            "{replaceWithChildrenElements: ['u', 'tr']}",
            "2<table><tbody><td>1</td></tbody></table>",
        ),
    ] {
        let got = cleaned(&mut p, markup, sanitizer);
        assert_eq!(got[1], want, "{markup}");
    }
}

#[test]
fn a_sanitizer_can_be_changed_and_read_back() {
    let mut p = page();
    let of = |by: &str| format!("JSON.stringify((s => {{ {by} }})(new Sanitizer({{}})))");
    let got = value(
        &mut p,
        &of("return [s.removeElement('p'), s.removeElement('p'), s.allowElement('p'),
            s.allowElement({name: 'p', attributes: []}), s.replaceElementWithChildren('b'),
            s.replaceElementWithChildren('html'), s.removeAttribute('id'), s.setDataAttributes(true),
            s.setComments(true), s.removeProcessingInstruction('x')]"),
    );
    assert_eq!(
        got,
        "[true,false,true,false,true,false,true,false,false,true]"
    );
    let got = value(
        &mut p,
        &of("s.removeElement('p'); s.removeElement('b'); s.removeElement({name: 'z', namespace: null});
            return s.get().removeElements.map(e => e.name + (e.namespace ? 1 : 0))"),
    );
    assert_eq!(got, r#"["z0","b1","p1"]"#);
}

#[test]
fn long_lists_and_much_that_goes_take_no_more_than_their_share() {
    let mut p = page();
    let begun = Instant::now();
    let got = value(
        &mut p,
        "var many = Array.from({length: 60000}, (_, i) => 'x-' + i);
        a.setHTML(many.map(n => '<' + n + '>').join('') + '<b>1</b>',
            {sanitizer: {replaceWithChildrenElements: many}});
        var first = a.innerHTML;
        a.setHTMLUnsafe(many.map(n => '<i ' + n + '></i>').join(''),
            {sanitizer: {elements: ['b', ...many], removeAttributes: many}});
        first + a.innerHTML",
    );
    assert_eq!(got, "<b>1</b>");
    assert!(begun.elapsed() < Duration::from_secs(60));
}

fn with_policies(body: &str) -> LivePage {
    let rule = "require-trusted-types-for 'script'";
    let options = Options {
        headers: vec![("Content-Security-Policy".into(), rule.into())],
        ..Options::default()
    };
    let body = format!("<div id=a></div><script>{TRY}</script>{body}");
    shown_with(options, &body, "").0
}

#[test]
fn a_page_that_asks_for_it_takes_only_markup_that_a_policy_has_looked_at() {
    let mut p = with_policies("");
    for (by, want) in [
        ("a.innerHTML = '<b>1</b>'", "TypeError"),
        ("a.insertAdjacentHTML('beforeend', '<b>1</b>')", "TypeError"),
        ("a.setHTMLUnsafe('<b>1</b>')", "TypeError"),
        ("a.setHTML('<b>1</b>'), a.innerHTML", "<b>1</b>"),
        ("var t = trustedTypes.createPolicy('p', {createHTML: s => s + '!', createParserOptions: o => o})", "undefined"),
        ("a.innerHTML = t.createHTML('<i>2</i>'), a.innerHTML", "<i>2</i>!"),
        // What the script asks for beyond the text has to be looked at too.
        ("a.setHTMLUnsafe(t.createHTML(''), {runScripts: true})", "TypeError"),
        (
            "a.setHTMLUnsafe('<u>3</u><s></s>', t.createParserOptions({sanitizer: {removeElements: ['s']}})),
            a.innerHTML",
            "<u>3</u>",
        ),
    ] {
        let by = match by.strip_prefix("var ") {
            Some(set) => format!("({set}, undefined)"),
            None => by.to_string(),
        };
        assert_eq!(value(&mut p, &format!("tried(() => ({by}))")), want, "{by}");
    }
}

#[test]
fn the_policy_named_default_can_clean_what_old_methods_are_given() {
    let mut p = with_policies(
        "<script>trustedTypes.createPolicy('default', {createParserOptions: (o, type, sink) =>
            ({sanitizer: {removeElements: ['s'], removeAttributes: ['id']}})})</script>",
    );
    let by = "a.innerHTML = '<b id=x>1</b><s>2</s>'; a.innerHTML";
    assert_eq!(value(&mut p, by), "<b>1</b>");
}
