use crate::live::{LivePage, Options};

fn page(html: &str) -> LivePage {
    let net = Box::new(crate::net::Offline::new());
    let mut p = LivePage::new("https://a.test/page", Options::default(), net);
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
         <i id=h><template shadowrootmode=open shadowrootadoptedstylesheets='red  red nowhere'>
             <b>x</b></template></i>",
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
    let mut p = page(&format!("<i id=g>{one}</i><i id=h>{one}</i>"));
    let same = "g.shadowRoot.adoptedStyleSheets[0] === h.shadowRoot.adoptedStyleSheets[0]";
    assert_eq!(says(&mut p, same), "true");
}
#[test]
fn a_label_of_the_host_is_that_of_the_control_inside_and_shows_only_the_host() {
    let mut p = page(
        "<label id=l for=h>Name</label><i id=h><template shadowrootmode=open \
         shadowrootreferencetarget=x><input id=x></template></i>",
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
        "<button id=b form=h>Go</button><i id=h><template shadowrootmode=open \
         shadowrootreferencetarget=f><form id=f><input></form></template></i>",
    );
    let seen = "const f = h.shadowRoot.getElementById('f'); let who = '';
         f.onsubmit = e => { who = e.composed + (e.submitter === b); e.preventDefault() };
         b.click(); [b.form === h, f.elements.length, f.elements[0] === b, who].join()";
    assert_eq!(says(&mut p, seen), "true,2,true,truetrue");
}
#[test]
fn a_command_is_heard_as_far_as_its_button_can_be_seen() {
    let mut p = page(
        "<i id=o><template shadowrootmode=open><button id=b command=--go commandfor=h></button>
         <i id=h><template shadowrootmode=open shadowrootreferencetarget=t><p id=t></p></template>
         </i></template></i>",
    );
    let seen = "const r = o.shadowRoot, h = r.getElementById('h'), b = r.getElementById('b');
         const t = h.shadowRoot.getElementById('t'), met = [];
         t.addEventListener('command', e => met.push(e.composedPath().at(-1) === r));
         h.addEventListener('command', e => met.push(e.source === b));
         o.addEventListener('command', e => met.push('out'));
         b.click(); met.join()";
    assert_eq!(says(&mut p, seen), "true,true");
}
