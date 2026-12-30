use crate::live::{LivePage, Options};

fn page(html: &str) -> LivePage {
    let net = Box::new(crate::net::Offline::new());
    let options = Options {
        fonts: Some(std::rc::Rc::new(kobo_flow::Average)),
        ..Options::default()
    };
    let mut p = LivePage::new("https://a.test/page", options, net);
    p.read(html);
    p.end();
    p
}
fn says(p: &mut LivePage, code: &str) -> String {
    let (Ok(v) | Err(v)) = p.eval(code);
    v
}

#[test]
fn markup_gives_a_shadow_tree_the_sheets_it_names_each_once() {
    let mut p = page(
        "<script type=importmap>{ \"imports\": {
             \"red\": \"data:text/css,b { color: rgb(255, 0, 0) }\" } }</script>
         <span id=h><template shadowrootmode=open shadowrootadoptedstylesheets='red  red nowhere'>
             <b>x</b></template></span>",
    );
    let seen = "const r = h.shadowRoot, all = r.adoptedStyleSheets;
         [all.length, getComputedStyle(r.querySelector('b')).color].join('|')";
    assert_eq!(says(&mut p, seen), "1|rgb(255, 0, 0)");
    let written = "h.getHTML({ shadowRoots: [h.shadowRoot] })
         .includes(' shadowrootadoptedstylesheets=\"red  red nowhere\"')";
    assert_eq!(says(&mut p, written), "true");
}
#[test]
fn two_trees_that_name_one_sheet_share_it() {
    let one = "<template shadowrootmode=open \
         shadowrootadoptedstylesheets='data:text/css,b{top:0}'></template>";
    let mut p = page(&format!("<span id=g>{one}</span><span id=h>{one}</span>"));
    let same = "g.shadowRoot.adoptedStyleSheets[0] === h.shadowRoot.adoptedStyleSheets[0]";
    assert_eq!(says(&mut p, same), "true");
}
#[test]
fn a_label_of_the_host_is_that_of_the_control_inside_and_shows_only_the_host() {
    let mut p = page(
        "<label id=l for=h>Name</label><span id=h><template shadowrootmode=open \
         shadowrootreferencetarget=x><input id=x></template></span>",
    );
    let seen = "const r = h.shadowRoot, x = r.getElementById('x');
         [l.control === h, x.labels[0] === l, r.referenceTarget].join()";
    assert_eq!(says(&mut p, seen), "true,true,x");
    let changed = "r.referenceTarget = null; [l.control, x.labels.length].join()";
    assert_eq!(says(&mut p, changed), ",0");
}
#[test]
fn a_button_outside_belongs_to_the_form_that_the_host_stands_for() {
    let mut p = page(
        "<button id=b form=h>Go</button><span id=h><template shadowrootmode=open \
         shadowrootreferencetarget=f><form id=f><input></form></template></span>",
    );
    let seen = "const f = h.shadowRoot.getElementById('f'); let who = '';
         f.onsubmit = e => { who = `${e.composed} ${e.submitter === b}`; e.preventDefault() };
         b.click(); [b.form === h, f.elements.length, f.elements[0] === b, who].join()";
    assert_eq!(says(&mut p, seen), "true,2,true,true true");
}
#[test]
fn a_command_is_heard_as_far_as_its_button_can_be_seen() {
    let mut p = page(
        "<span id=o><template shadowrootmode=open><button id=b command=--go commandfor=h></button>
         <span id=h><template shadowrootmode=open shadowrootreferencetarget=t><p id=t></p></template>
         </span></template></span>",
    );
    let seen = "const r = o.shadowRoot, h = r.getElementById('h'), b = r.getElementById('b');
         const t = h.shadowRoot.getElementById('t'), met = [];
         t.addEventListener('command', e => met.push(e.composedPath().at(-1) === r));
         h.addEventListener('command', e => met.push(e.source === b));
         o.addEventListener('command', e => met.push('out'));
         b.click(); met.join()";
    assert_eq!(says(&mut p, seen), "true,true");
}

#[test]
fn a_host_is_found_through_other_selectors_only_without_a_default_namespace() {
    let of = |first: &str, rule: &str| {
        let html = format!(
            "<div id=h><template shadowrootmode=open><style>{first} {rule}{{color:rgb(1, 2, 3)}}\
             </style></template></div>"
        );
        says(&mut page(&html), "getComputedStyle(h).color")
    };
    let space = "@namespace 'http://www.w3.org/1999/xhtml';";
    assert_eq!(of("", ":is(:host)"), "rgb(1, 2, 3)");
    assert_eq!(of(space, ":host"), "rgb(1, 2, 3)");
    assert_eq!(of(space, ":host(#h)"), "rgb(1, 2, 3)");
    for rule in [":is(:host)", ":where(:host)", ":not(:not(:host))"] {
        assert_eq!(of(space, rule), "rgb(0, 0, 0)", "{rule}");
    }
}

#[test]
fn a_place_in_a_fixed_box_that_a_script_may_not_see_is_told_from_the_window() {
    // Places are only known where there are letters to lay out.
    let options = Options {
        fonts: Some(std::rc::Rc::new(kobo_flow::Average)),
        ..Options::default()
    };
    let net = Box::new(crate::net::Offline::new());
    let mut p = LivePage::new("https://a.test/page", options, net);
    p.read(
        "<body style='margin:0'><div style='position:relative;margin:30px'><div id=h>
         <template shadowrootmode=closed><div style='position:fixed;left:5px;top:6px;padding:7px'>
         <slot></slot></div></template><p id=t style='margin:0'>x</p></div></div>",
    );
    p.end();
    let script = "[t.offsetParent, t.offsetLeft, t.offsetTop].join()";
    assert_eq!(says(&mut p, script), ",12,13");
}

#[test]
fn a_document_in_xml_brings_its_elements_to_life_before_what_is_in_them() {
    let options = crate::Options::default();
    let net = Box::new(crate::net::Offline::new());
    let mut p = LivePage::new("https://a.test/", options, net);
    p.set_type("application/xhtml+xml");
    p.read(
        "<html xmlns='http://www.w3.org/1999/xhtml'><body><script>
         var log = [];
         customElements.define('a-b', class extends HTMLElement {
             constructor() { super(); log.push(this.childNodes.length, this.id) } });
         customElements.define('c-d', class extends HTMLInputElement {
             constructor() { super(); log.push(this.type) } }, { extends: 'input' });
         </script><a-b id='x'>text</a-b><input is='c-d' id='y' type='checkbox'/>
         <a-b id='z' customelementregistry=''/></body></html>",
    );
    p.end();
    let script = "const of = id => document.getElementById(id);
        log.concat(of('x').textContent, of('y').type, String(of('z').customElementRegistry)).join()";
    assert_eq!(says(&mut p, script), "0,,text,text,checkbox,null");
}

#[test]
fn an_element_of_the_page_that_is_edited_away_is_not_made_a_second_time() {
    let mut p = page("<div id=e contenteditable></div>");
    let script = "let made = 0;
        customElements.define('a-b', class extends HTMLElement { constructor() { super(); made++ } });
        e.append(document.createElement('a-b')); e.focus(); getSelection().collapse(e, 1);
        document.execCommand('delete'); made";
    assert_eq!(says(&mut p, script), "1");
}
