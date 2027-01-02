//! A page may put unknown elements into each other as deep as it likes, and
//! nothing that goes over such a page may take longer for every level that is
//! around it: 24,000 levels are read in a moment and would be busy for minutes.

use crate::live::{LivePage, Options};
use crate::net::Offline;
use std::rc::Rc;
use std::time::Instant;

fn page() -> LivePage {
    let options = Options {
        width: 500,
        height: 600,
        book: Some(Rc::new(kobo_paint::FontBook::new())),
        patience: std::time::Duration::from_secs(60),
        ..Options::default()
    };
    let net = Box::new(Offline::new());
    let mut p = LivePage::new("https://a.test/page", options, net);
    p.read("<!DOCTYPE html><body><script>let d, a, last;</script>");
    p.end();
    p
}
/// Seconds that `walk` takes with so many levels.
fn time(levels: usize, inside: &str, is_in: bool, walk: &mut dyn FnMut(&mut LivePage)) -> f64 {
    let mut p = page();
    let put = if is_in {
        "document.body.append(d);"
    } else {
        ""
    };
    let code = format!(
        "d = document.createElement('div'); d.innerHTML = {inside:?}.repeat({levels}) + 'x';
         a = [...d.querySelectorAll('*')]; last = a[a.length - 1]; {put} a.length"
    );
    p.eval(&code).expect("a deep tree");
    if is_in {
        p.scene();
    }
    let begun = Instant::now();
    walk(&mut p);
    begun.elapsed().as_secs_f64()
}
/// With four times the levels it takes about four times as long. A program
/// that runs beside the tests can be in the way, so that is tried again.
fn is_even(what: &str, inside: &str, is_in: bool, walk: &mut dyn FnMut(&mut LivePage)) {
    let deepest = 24_000 / inside.matches("<").count();
    let mut said = Vec::new();
    for _ in 0..6 {
        let few = time(deepest / 4, inside, is_in, walk);
        let many = time(deepest, inside, is_in, walk);
        if many < 7.0 * few + 0.02 {
            return;
        }
        said.push((few, many));
    }
    panic!("{what} over {inside}: {said:?}");
}

const LEVEL: &str = "<x-own>";

#[test]
fn what_scripts_do_with_a_tree_does_not_grow_with_the_levels_around() {
    for walk in [
        "d.outerHTML",
        "new XMLSerializer().serializeToString(d)",
        "new DOMParser().parseFromString('<a>'.repeat(a.length) + '</a>'.repeat(a.length), 'text/xml')",
        "d.cloneNode(true)",
        "document.implementation.createHTMLDocument('').adoptNode(d)",
        "d.isEqualNode(d.cloneNode(true))",
        "d.textContent",
        "d.normalize()",
        "for (const e of a.reverse()) e.remove()",
        "let e = d; for (const _ of a) { const n = document.createElement('p'); n.append('x'); e.append(n); e = n }",
        "let e = d; for (const _ of a) { const n = document.createElement('p'); n.append(e); e = n }",
        "d.querySelectorAll('em x-own, x-own x-own b, :not(em x-own), x-own:has(em), :lang(de), :dir(rtl)')",
        "const w = document.createTreeWalker(d); while (w.nextNode()); while (w.previousNode());",
        "const r = document.createRange(); r.setStart(d, 0); r.setEnd(last, 1); `${r}`; r.cloneContents(); r.extractContents()",
        "document.evaluate('count(.//em/ancestor::*) + count(.//x-own)', d)",
        "last.dispatchEvent(new Event('some', { bubbles: true }))",
    ] {
        is_even(walk, LEVEL, false, &mut |p| {
            p.eval(&format!("{{ {walk} }} 1")).expect(walk);
        });
    }
}
#[test]
fn what_scripts_do_with_a_page_does_not_grow_with_the_levels_around() {
    for walk in [
        "a.forEach((e, i) => e.id = i); document.getElementById('7')",
        "for (const e of a) e.className = 'c'; d.offsetHeight",
        "d.style.color = 'red'; d.offsetHeight",
        "d.style.display = 'none'; d.offsetHeight; d.style.display = ''; d.offsetHeight",
        "const o = document.createElement('p'); document.body.append(o); o.append(d); d.offsetHeight",
        "d.remove(); document.body.offsetHeight",
        "d.innerText",
        "for (const e of a) e.getBoundingClientRect()",
        "const r = document.createRange(); r.selectNodeContents(d); r.getClientRects()",
        "getSelection().selectAllChildren(d); `${getSelection()}`",
        "document.elementsFromPoint(9, 9)",
        "last.click(); last.scrollIntoView(); last.tabIndex = 0; last.focus()",
        "d.inert = true; d.offsetHeight",
        "const o = new MutationObserver(() => 1); o.observe(d, { subtree: true, attributes: true });
         for (const e of a) e.setAttribute('b', ''); o.takeRecords()",
    ] {
        for inside in [LEVEL, "<x-own>a b<!-- -->"] {
            is_even(walk, inside, true, &mut |p| {
                p.eval(&format!("{{ {walk} }} 1")).expect(walk);
            });
        }
    }
}
#[test]
fn controls_find_their_form_however_deep_they_are() {
    let walk = "const f = document.createElement('form'); f.append(d); document.body.append(f);
        f.elements.length + [...new FormData(f)].length; f.checkValidity();
        f.querySelectorAll(':disabled, :invalid')";
    // The parser goes up from each control by itself, so scripts make these.
    is_even(walk, LEVEL, false, &mut |p| {
        let more = "for (const e of a.filter((_, i) => i % 4 == 0)) {
            const n = document.createElement('input'); n.name = 'n'; e.append(n) }";
        p.eval(&format!("{{ {more} {walk} }} 1")).expect(walk);
    });
}
#[test]
fn what_is_shown_of_a_page_does_not_grow_with_the_levels_around() {
    type Walk = fn(&mut LivePage);
    let walks: [(&str, Walk); 5] = [
        ("snapshot", |p| assert!(p.snapshot().len() > 10)),
        ("html", |p| assert!(p.html().len() > 10)),
        ("scene", |p| {
            p.eval("d.style.color = 'red'").expect("another colour");
            assert!(p.scene().is_some());
        }),
        ("first screen", |p| {
            p.first_screen();
        }),
        ("size", |p| {
            p.resize(300, 900, 1.0);
            assert!(p.scene().is_some());
        }),
    ];
    for (name, walk) in walks {
        for inside in [LEVEL, "<x-own>a <a href=x>b</a>", "<ins>a"] {
            is_even(name, inside, true, &mut |p| walk(p));
        }
    }
}
#[test]
fn events_that_one_call_sends_from_deep_in_a_page_leave_nothing_behind() {
    let mut p = page();
    let code = "let at = document.body;
        for (let i = 0; i < 1000; i++) at = at.appendChild(document.createElement('b'));
        at.insertAdjacentHTML('beforeend', '<iframe></iframe>'.repeat(40));
        at.childElementCount + '' + frames.length";
    assert_eq!(p.eval(code).unwrap(), "4040");
    // The list never gets smaller, so this is the most it was while that ran.
    let held = p.vm.heap.temps.capacity();
    assert!(held < 20_000, "{held}");
}
#[test]
fn frames_count_as_what_they_take_from_when_they_are_made() {
    // Thousands of them once took more than a whole page may, and nothing knew.
    const MANY: usize = 500;
    let mut p = page();
    p.eval("1").unwrap();
    let before = p.vm.heap.beside;
    let code =
        format!("document.body.innerHTML = '<iframe></iframe>'.repeat({MANY}); frames.length");
    assert_eq!(p.eval(&code).unwrap(), "500");
    let least = MANY * crate::budget::FRAME;
    let more = p.vm.heap.beside - before;
    assert!(more > least, "{more}");
    // They still do once everything has been counted anew, until they are gone.
    let all = p.page().weigh_all();
    p.eval("document.body.innerHTML = ''; 1").unwrap();
    let left = p.page().weigh_all();
    assert!(all > left + least, "{all} {left}");
}
#[test]
fn a_box_that_stays_on_the_screen_is_measured_once_for_all_in_it() {
    // Each point asked for looks at every box, and each of those asks for the
    // one around it, which is as long as they are many.
    let mut p = page();
    let code = "document.body.innerHTML = `<span style='position:sticky;top:0'>${
            '<div><b>x</b></div>'.repeat(3000)}</span>`;
        let found = 0;
        for (let i = 0; i < 20; i++) found += document.elementsFromPoint(12, 20 + i).length > 2;
        found";
    let start = std::time::Instant::now();
    assert_eq!(p.eval(code).unwrap(), "20");
    let took = start.elapsed().as_secs_f64();
    assert!(took < 10.0, "{took}");
}
#[test]
fn a_line_under_text_is_drawn_once_however_many_elements_ask_for_it() {
    use kobo_paint::scene::Item;
    let lines = |inside: &str| {
        let mut p = page();
        let code = format!("document.body.innerHTML = {inside:?}; 1");
        p.eval(&code).expect("some text");
        let scene = p.scene().expect("a scene");
        let lines = |i: &Item| match i {
            Item::Line { .. } => 1,
            Item::Strokes(s) => s.lines.len(),
            _ => 0,
        };
        scene.items.iter().map(lines).sum::<usize>()
    };
    let one = lines("<u>nnn</u>");
    assert!(one > 0);
    assert_eq!(lines("<u><ins><u>nnn</u></ins></u>"), one);
    // Each colour is a line of its own, and so is each that lets others through.
    assert_eq!(lines("<u>n<u style='color:red'>nnn</u></u>"), 3 * one);
    let faint = "<u style='text-decoration-color:#0008'>";
    assert_eq!(lines(&format!("{faint}{faint}nnn</u></u>")), 2 * one);
}

#[test]
fn elements_without_boxes_in_each_other_do_not_each_keep_all_that_is_in_them() {
    let inside = "<b style='display:contents'><i>y</i>";
    is_even("made", inside, true, &mut |p| {
        p.eval("d.remove(); document.body.append(d); d.offsetHeight")
            .expect("it is laid out");
    });
    is_even("changed in each", inside, true, &mut |p| {
        p.eval("a.forEach(e => e.append('z')); d.offsetHeight")
            .expect("it is laid out");
    });
}
#[test]
fn what_is_in_an_element_without_a_box_may_come_and_go_and_change_places() {
    let mut p = page();
    let made = "document.body.innerHTML = `<div id=o style='width:400px'><b id=c
            style='display:contents'><b id=k style='display:contents'><p id=x>x</p><p id=y>y</p>
            </b></b><p id=z>z</p></div>`;
        window.at = () => [...document.querySelectorAll('p')]
            .sort((a, b) => a.offsetTop - b.offsetTop).map(e => e.id).join('');
        at()";
    let mut says = |code: &str, wanted: &str| {
        assert_eq!(p.eval(code).as_deref(), Ok(wanted), "{code}");
    };
    says(made, "xyz");
    says("k.append(x); at()", "yxz");
    says("k.append(y); k.dir = 'rtl'; c.lang = 'ar'; at()", "xyz");
    says("c.append(x); k.style.display = 'block'; at()", "yxz");
    says("o.append(c); at()", "zyx");
    says("k.style.display = 'contents'; o.prepend(y); at()", "yzx");
    says(
        "c.style.display = 'none'; [at(), x.offsetHeight].join()",
        "xyz,0",
    );
    says("c.style.display = 'contents'; k.append(z); at()", "yzx");
}
