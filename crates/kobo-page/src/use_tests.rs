//! What happens when somebody uses a page that is laid out here.

use crate::ask::Ask;
use crate::fill::Entry;
use crate::live::{LivePage, Options};
use std::rc::Rc;

/// A page in a window of 500 by 600, without the margins of its body.
fn page(html: &str) -> LivePage {
    page_as_is(&format!(
        "<!DOCTYPE html><style>body {{ margin: 0 }}</style>{html}"
    ))
}
fn page_as_is(html: &str) -> LivePage {
    let options = Options {
        width: 500,
        height: 600,
        book: Some(Rc::new(kobo_paint::FontBook::new())),
        ..Options::default()
    };
    let net = Box::new(crate::net::Offline::new());
    let mut p = LivePage::new("https://a.test/page", options, net);
    p.read(html);
    p.end();
    p.scene();
    p.asks();
    p
}
fn says(p: &mut LivePage, code: &str) -> String {
    let (Ok(v) | Err(v)) = p.eval(code);
    v
}
fn node(p: &mut LivePage, id: &str) -> u32 {
    let doc = crate::page::page(&mut p.vm).main_doc();
    let dom = &crate::page::page(&mut p.vm).dom;
    dom.by_id(doc, &id.into()).expect("it is there").raw()
}

#[test]
fn a_document_that_is_a_drawing_is_as_large_as_its_window_and_touched_in_all_of_it() {
    let mut p = page(
        "<iframe id=f style='width:400px;height:300px;border:0'></iframe><script>
         const drawing = `<svg xmlns='http://www.w3.org/2000/svg'>
             <rect id='r' x='285' y='185' width='30' height='30'/></svg>`;
         f.src = URL.createObjectURL(new Blob([drawing], { type: 'image/svg+xml' }))</script>",
    );
    p.run(std::time::Duration::from_millis(300));
    let size = "const d = f.contentDocument, b = d.documentElement.getBoundingClientRect();
         [b.width, b.height, d.elementFromPoint(300, 200).id].join()";
    assert_eq!(says(&mut p, size), "400,300,r");
}
#[test]
fn a_page_that_scrolls_itself_tells_the_program_where_to() {
    let mut p = page("<div style='height:5000px'></div>");
    says(&mut p, "scrollTo(0, 700)");
    assert_eq!(p.asks(), [Ask::Scroll(0, 700)]);
}
#[test]
fn focus_goes_to_the_middle_only_of_what_is_out_of_sight() {
    let mut p = page(
        "<style>body { margin: 0 }</style><div id=all tabindex=-1 style='height:5000px'>
         <button id=low style='position:absolute;top:3000px;height:20px'>Low</button></div>",
    );
    // It fills the screen already.
    assert_eq!(says(&mut p, "all.focus(); scrollY + ''"), "0");
    says(&mut p, "scrollTo(0, 900); all.focus()");
    assert_eq!(says(&mut p, "scrollY + ''"), "900");
    assert_eq!(
        says(
            &mut p,
            "low.focus(); Math.round(low.getBoundingClientRect().y + 10 - innerHeight / 2) + ''"
        ),
        "0"
    );
}
#[test]
fn a_script_can_link_to_a_passage_still_to_be_read() {
    let with = |next: &str| {
        let mut p = page(&format!(
            "<script>
             window.early = document.readyState === 'loading' && !document.getElementById('target');
             location.hash = ':~:text=some%20words';
             {next}
             </script>
             <div style='height:1800px'></div>
             <p id=target>There are some words here.</p>
             <div style='height:1800px'></div>"
        ));
        p.pass(std::time::Duration::from_millis(500));
        assert_eq!(says(&mut p, "early"), "true");
        p
    };
    let mut p = with("");
    assert_eq!(says(&mut p, "scrollY > 0"), "true");
    assert_eq!(
        says(
            &mut p,
            "const pos = document.getElementById('target').getBoundingClientRect();
             pos.top >= 0 && pos.bottom <= innerHeight"
        ),
        "true"
    );
    assert_eq!(says(&mut p, "location.href.includes('some')"), "false");

    // A newer navigation before the end of the document wins.
    let mut p = with("location.hash = 'top'");
    assert_eq!(says(&mut p, "scrollY"), "0");
    assert_eq!(says(&mut p, "location.hash"), "#top");
}

#[test]
fn a_place_in_the_page_stops_below_the_bar_that_stays_at_the_top() {
    let mut p = page(
        "<style>html { scroll-padding-top: 60px } h2 { margin: 0; scroll-margin-top: 1em;
         font-size: 20px }</style><a id=a href='#here'>there</a>
         <div style='height:2000px'></div><h2 id=here>here</h2><div style='height:2000px'></div>",
    );
    let a = node(&mut p, "a");
    p.tap(a);
    assert_eq!(
        says(&mut p, "here.getBoundingClientRect().y.toFixed()"),
        "80"
    );
    let asks = p.asks();
    assert!(asks.iter().any(|a| matches!(a, Ask::Scroll(0, _))));
    assert!(!asks.iter().any(|a| matches!(a, Ask::Show(_))));
}
#[test]
fn a_place_is_shown_even_if_a_listener_gives_the_page_another_address() {
    let mut p = page(
        "<a id=a href='#here'>there</a><div style='height:2000px'></div><p id=here>here</p>
         <div style='height:2000px'></div>
         <script>onpopstate = () => history.replaceState(null, '', '/page?q=1')</script>",
    );
    let a = node(&mut p, "a");
    p.tap(a);
    assert_eq!(
        says(&mut p, "location.search + (scrollY > 1500)"),
        "?q=1true"
    );
    let target = "(document.querySelector(':target') ?? {}).id";
    assert_eq!(says(&mut p, target), "here");
    says(&mut p, "history.pushState(null, '', '#a')");
    assert_eq!(says(&mut p, target), "here");
}
#[test]
fn what_is_in_a_menu_that_stays_in_the_window_does_not_scroll_the_page() {
    let mut p = page(
        "<div style='position:fixed;top:0;height:200px;overflow:auto'>
         <div style='height:150px'></div><p id=a style='height:300px'>in the menu</p></div>
         <div style='height:3000px'></div>",
    );
    says(&mut p, "a.scrollIntoView()");
    assert_eq!(
        says(&mut p, "[scrollY, a.parentNode.scrollTop > 100].join()"),
        "0,true"
    );
}
#[test]
fn a_label_ticks_a_box_that_is_hidden_without_giving_it_the_focus() {
    let mut p = page(
        "<style>.off { display: none }</style><input id=a type=checkbox class=off>
         <label id=l for=a>menu</label><input id=b type=checkbox><label id=m for=b>x</label>",
    );
    let l = node(&mut p, "l");
    p.tap(l);
    assert_eq!(
        says(&mut p, "a.checked + document.activeElement.tagName"),
        "trueBODY"
    );
    let m = node(&mut p, "m");
    p.tap(m);
    assert_eq!(
        says(&mut p, "b.checked + document.activeElement.id"),
        "trueb"
    );
}
#[test]
fn a_cover_made_before_what_is_in_an_element_is_found_as_that_element() {
    let mut p = page(
        "<style>#menu::before { content: ''; position: fixed; inset: 0 }
         #through::before { content: ''; position: fixed; inset: 0; pointer-events: none }
         </style><p id=text style='margin:0'>text</p><div id=menu>menu</div>
         <div id=through></div>",
    );
    assert_eq!(says(&mut p, "document.elementFromPoint(9, 9).id"), "menu");
    // The lower edge of the window is not in it.
    let edge = "document.elementFromPoint(9, innerHeight - 1) !== null
        && document.elementFromPoint(9, innerHeight) === null";
    assert_eq!(says(&mut p, edge), "true");
}
#[test]
fn what_is_in_a_float_or_a_line_lies_over_the_box_it_is_in() {
    let mut p = page(
        "<div id=f style='float:left;width:300px'><h2 id=h style='margin:0'>head</h2></div>
         <div style='clear:both'></div><span id=s style='position:relative'>
         <div id=d style='height:30px'>block</div></span>",
    );
    let at = |id: &str| {
        format!(
            "{{ const r = {id}.getBoundingClientRect();
             document.elementFromPoint(r.x + 5, r.y + 5).id }}"
        )
    };
    assert_eq!(says(&mut p, &at("h")), "h");
    assert_eq!(says(&mut p, &at("d")), "d");
}
#[test]
fn a_touch_finds_the_shape_of_a_drawing_that_is_there() {
    let mut p = page(
        "<svg id=s style='display:block' width=100 height=100 viewBox='0 0 50 50'>
         <defs><clipPath id=c><rect width=5 height=50 /></clipPath></defs>
         <circle id=o cx=10 cy=10 r=10 />
         <rect id=r x=30 width=20 height=20 clip-path='url(#c)' />
         <path id=l d='M0 40H50' stroke=red stroke-width=4 />
         <path id=q d='M25 25h20v10z' pointer-events=none /></svg>",
    );
    let at = "[[20, 20], [39, 1], [70, 10], [50, 83], [50, 90], [80, 55]]
        .map(p => document.elementFromPoint(...p).id).join()";
    // The clip path leaves none of the rectangle.
    assert_eq!(says(&mut p, at), "o,s,s,l,s,s");
}
#[test]
fn a_touch_goes_past_what_is_cut_off_a_box() {
    let mut p = page(
        "<style>div { position: absolute; width: 100px; height: 100px }</style>
         <div id=under style='width:400px'></div>
         <div id=round style='border-radius:50%'></div>
         <div id=cut style='left:100px;clip-path:polygon(0 0, 100% 0, 0 100%)'></div>
         <div style='left:200px;border-radius:50%;overflow:hidden'>
         <div id=inner></div></div>",
    );
    let at = "[[50, 50], [5, 5], [110, 10], [190, 90], [250, 50], [205, 5]]
        .map(p => document.elementFromPoint(...p).id).join()";
    assert_eq!(says(&mut p, at), "round,under,cut,under,inner,under");
}
#[test]
fn a_card_that_is_turned_around_is_touched_on_its_back() {
    let mut p = page(
        "<style>body { perspective: 500px } div { position: absolute; width: 100px;
         height: 100px } .side { backface-visibility: hidden }</style>
         <div id=card style='transform-style:preserve-3d;transform:rotateY(180deg)'>
         <div class=side id=back style='transform:rotateY(180deg)'></div>
         <div class=side id=front></div></div>
         <div id=far style='left:200px;transform:translateZ(-500px)'></div>",
    );
    assert_eq!(says(&mut p, "document.elementFromPoint(50, 50).id"), "back");
    says(&mut p, "card.style.transform = 'none'");
    assert_eq!(
        says(&mut p, "document.elementFromPoint(50, 50).id"),
        "front"
    );
    // Twice as far away it is half as large, and nearer to the middle.
    let wide = "far.getBoundingClientRect().width + ''";
    assert_eq!(says(&mut p, wide), "50");
}
#[test]
fn a_text_that_is_entered_at_once_comes_with_a_key() {
    let mut p = page(
        "<input id=a><script>var log = [];
         for (const t of ['keydown', 'input', 'keyup'])
             a.addEventListener(t, e => log.push(t + (e.key ?? '') + a.value));</script>",
    );
    let a = node(&mut p, "a");
    p.fill(a, &Entry::Text("two".into()));
    p.fill(a, &Entry::Text("tw".into()));
    assert_eq!(
        says(&mut p, "log.join()"),
        "keydowno,inputtwo,keyupotwo,keydownBackspacetwo,inputtw,keyupBackspacetw"
    );
}
#[test]
fn a_change_listener_adds_an_item_only_when_the_reader_presses_return() {
    let mut p = page(
        "<input id=task><ul id=items></ul><script>
         task.onchange = () => {
           const item = document.createElement('li');
           item.textContent = task.value;
           item.onclick = () => { item.remove(); task.focus() };
           items.append(item);
           task.value = '';
         };</script>",
    );
    let task = node(&mut p, "task");
    assert!(p.fill(task, &Entry::Text("browse test".into())));
    assert_eq!(p.typed_in(), Some(task));
    assert_eq!(
        says(&mut p, "task.value + items.children.length"),
        "browse test0"
    );
    assert!(p.send(task));
    assert_eq!(says(&mut p, "task.value + items.children.length"), "1");
    assert_eq!(says(&mut p, "items.innerText.trim()"), "browse test");
    says(&mut p, "items.firstChild.click()");
    assert_eq!(says(&mut p, "items.children.length"), "0");
    assert_eq!(p.typed_in(), Some(task));
}

#[test]
fn a_field_commits_only_the_net_edit_once_even_if_an_input_listener_blurs_it() {
    let mut p = page(
        "<textarea id=a>one</textarea><script>var changes = [];
         a.onchange = () => changes.push(a.value);</script>",
    );
    let a = node(&mut p, "a");
    p.fill(a, &Entry::Text("two".into()));
    p.fill(a, &Entry::Text("one".into()));
    says(&mut p, "a.blur()");
    assert_eq!(says(&mut p, "changes.length"), "0");
    p.fill(a, &Entry::Text("two".into()));
    assert_eq!(says(&mut p, "changes.length"), "0");
    says(&mut p, "a.oninput = () => a.blur()");
    p.fill(a, &Entry::Text("three".into()));
    assert_eq!(says(&mut p, "changes.join()"), "three");
}

#[test]
fn a_page_copies_through_a_field_that_it_selects() {
    let mut p = page(
        "<button id=a onclick=\"const t = document.createElement('textarea');
         t.value = 'words'; document.body.append(t); t.select();
         done = document.execCommand('copy')\">copy</button>",
    );
    let a = node(&mut p, "a");
    p.tap(a);
    assert_eq!(says(&mut p, "done"), "true");
    let copied = |a: &Ask| matches!(a, Ask::Copy(..));
    assert!(p.asks().iter().any(copied));
}
#[test]
fn the_text_of_a_page_leaves_out_what_is_in_a_slot_that_is_hidden() {
    let mut p = page(
        "<div id=a><template shadowrootmode=open><slot name=b></slot>
         <slot name=m style='display:none'></slot></template><b slot=b>Menu</b><i slot=m>One</i>
         </div>",
    );
    assert_eq!(says(&mut p, "a.innerText.trim()"), "Menu");
}
#[test]
fn a_field_that_is_to_look_like_a_cell_can_be_written_in() {
    let mut p = page(
        "<div style='display:table;width:300px'><div><input id=a style='display:table-cell;
         width:100%;box-sizing:border-box'></div></div>",
    );
    assert_eq!(says(&mut p, "a.offsetWidth"), "300");
}

#[test]
fn a_button_without_a_use_of_its_own_leaves_the_tap_to_the_link_around_it() {
    let mut p = page(
        "<a href='#one'><button id=a>One</button></a>
         <form onsubmit='document.title += 1; return false'><a href='#two'><button id=b>Two</button></a></form>",
    );
    says(&mut p, "a.click()");
    assert_eq!(says(&mut p, "location.hash"), "#one");
    says(&mut p, "b.click()");
    assert_eq!(says(&mut p, "location.hash + document.title"), "#one1");
}

#[test]
fn a_list_that_was_hidden_shows_the_same_part_when_it_is_back() {
    let mut p = page(
        "<div id=m><div id=l style='overflow:auto;height:50px'><p style='height:500px'>a</div></div>",
    );
    says(&mut p, "l.scrollTop = 40; m.style.display = 'none'");
    assert_eq!(says(&mut p, "l.scrollTop"), "0");
    says(&mut p, "m.style.display = ''");
    assert_eq!(says(&mut p, "l.scrollTop"), "40");
}

/// Elements in each other, the innermost with this markup.
const DEEP: &str =
    "<p>x</p><script>let at = document.body.appendChild(document.createElement('div'));
    at.id = 'top';
    for (let i = 0; i < 3000; i++) at = at.appendChild(document.createElement('div'));
    at.innerHTML = '<b id=a>a</b> <b id=b>b</b>'</script>";

#[test]
fn elements_around_the_pointer_cost_nothing_unless_somebody_listens() {
    let mut p = page(DEEP);
    let (a, b) = (node(&mut p, "a"), node(&mut p, "b"));
    p.tap(a);
    let before = p.vm.heap_bytes();
    p.tap(b);
    // An event for each of those around it takes far more.
    assert!(p.vm.heap_bytes() < before + 100_000);
    // Nor do all of them have one because one of them listens.
    says(
        &mut p,
        "top.onmouseleave = top.onmouseenter = e => { document.title += e.type }; 1",
    );
    p.tap(a);
    assert!(p.vm.heap_bytes() < before + 100_000);
}
#[test]
fn whoever_listens_hears_what_the_pointer_enters_and_leaves() {
    let mut p = page(
        "<div id=o><p id=a>a</p><p id=b onmouseenter='told.push(\"b in\")'>b</p></div><p id=c>c</p>
         <script>const told = [];
         for (const e of [o, a, c]) for (const k of ['mouseenter', 'mouseleave'])
             e.addEventListener(k, () => told.push(e.id + (k == 'mouseenter' ? ' in' : ' out')))
         </script>",
    );
    for id in ["a", "b", "c"] {
        let n = node(&mut p, id);
        p.tap(n);
    }
    assert_eq!(
        says(&mut p, "told.join()"),
        "o in,a in,a out,b in,o out,c in"
    );
    // The page can take what those hear who do not listen themselves.
    says(
        &mut p,
        "document.addEventListener('mouseenter', e => told.push('at ' + e.target.id), true); 1",
    );
    let n = node(&mut p, "b");
    p.tap(n);
    assert_eq!(
        says(&mut p, "told.slice(6).join()"),
        "c out,at o,o in,at b,b in"
    );
}
#[test]
fn whoever_listens_hears_of_slots_that_change() {
    let mut p = page(
        "<div id=h></div><script>const told = [];
         const root = h.attachShadow({ mode: 'open' });
         root.innerHTML = '<slot></slot><slot name=n onslotchange=\"told.push(1)\"></slot>';
         h.append('a')</script>",
    );
    assert_eq!(says(&mut p, "told.join()"), "");
    says(&mut p, "h.innerHTML = '<b slot=n>b</b>'");
    assert_eq!(says(&mut p, "told.join()"), "1");
    says(
        &mut p,
        "root.addEventListener('slotchange', e => told.push(e.target.name + 2)); h.append('c')",
    );
    assert_eq!(says(&mut p, "told.join()"), "1,2");
}

#[test]
fn a_frame_is_drawn_even_if_the_page_around_it_may_not_look_into_it() {
    for sandbox in ["", "sandbox"] {
        let mut p = page(&format!("<iframe id=f {sandbox} srcdoc='<p>x'></iframe>"));
        p.run(std::time::Duration::from_millis(100));
        let looks = says(&mut p, "f.contentDocument != null");
        assert_eq!(looks, sandbox.is_empty().to_string());
        let scene = p.scene().expect("there is something to paint");
        let is_text = |i: &kobo_paint::scene::Item| matches!(i, kobo_paint::scene::Item::Text(_));
        assert!(scene.items.iter().any(is_text), "{sandbox}");
    }
}
#[test]
fn an_object_is_as_large_as_a_frame_once_its_page_is_there() {
    let mut p = page("<object id=o>nothing</object>");
    assert!(says(&mut p, "o.offsetWidth < 200") == "true");
    says(&mut p, "o.data = 'data:text/html,<p>x'");
    p.run(std::time::Duration::from_millis(100));
    assert_eq!(
        says(&mut p, "[o.offsetWidth, o.offsetHeight].join()"),
        "300,150"
    );
    says(&mut p, "o.data = ''");
    assert!(says(&mut p, "o.offsetWidth < 200") == "true");
}

#[test]
fn what_stands_in_an_object_has_no_box_once_the_page_of_the_object_is_there() {
    let mut p = page("<object id=o><embed id=e><b id=b>nothing</b></object>");
    let boxes = "[e, b].map(x => x.getClientRects().length).join()";
    assert_eq!(says(&mut p, boxes), "1,1");
    says(&mut p, "o.data = 'data:text/html,<p>x'");
    p.run(std::time::Duration::from_millis(100));
    assert_eq!(says(&mut p, boxes), "0,0");
    says(&mut p, "o.data = ''");
    assert_eq!(says(&mut p, boxes), "1,1");
}

#[test]
fn an_object_shows_a_picture_as_large_as_it_is_and_nothing_that_stands_in_it() {
    let gif = "data:image/gif;base64,R0lGODlhBwADAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";
    let mut p = page("<object id=o><b id=b>nothing</b></object><embed id=e>");
    assert_eq!(says(&mut p, "e.offsetWidth"), "0");
    says(&mut p, &format!("o.data = e.src = '{gif}'"));
    p.run(std::time::Duration::from_millis(100));
    let sizes = "[o, e].map(x => [x.offsetWidth, x.offsetHeight]).join()";
    assert_eq!(says(&mut p, sizes), "7,3,7,3");
    assert_eq!(says(&mut p, "b.getClientRects().length"), "0");
    says(&mut p, "o.data = 'data:image/png,none'");
    p.run(std::time::Duration::from_millis(100));
    assert_eq!(says(&mut p, "b.getClientRects().length"), "1");
}
#[test]
fn what_stands_in_an_object_is_loaded_only_when_the_object_has_nothing_to_show() {
    let inner = "<object id=i data='data:text/html,in'></object>";
    for (data, loads) in [("text/html,out", false), ("x/unheard-of,out", true)] {
        let mut p = page(&format!("<object id=o data='data:{data}'>{inner}</object>"));
        p.run(std::time::Duration::from_millis(100));
        let has_page = says(&mut p, "i.contentWindow != null");
        assert_eq!(has_page, loads.to_string(), "{data}");
        says(&mut p, "o.data = ''");
        p.run(std::time::Duration::from_millis(100));
        assert_eq!(says(&mut p, "i.contentWindow != null"), "true", "{data}");
    }
}

/// A page that is still being read, with fonts to lay it out by.
fn beginning(html: &str) -> LivePage {
    let options = Options {
        width: 500,
        height: 600,
        book: Some(Rc::new(kobo_paint::FontBook::new())),
        ..Options::default()
    };
    let net = Box::new(crate::net::Offline::new());
    let mut p = LivePage::new("https://a.test/page", options, net);
    p.read(html);
    p
}
#[test]
fn what_is_read_into_a_deep_page_is_made_once() {
    for of in ["", " style='display:none'"] {
        let mut p = beginning(&format!("<!DOCTYPE html><p{of}><x-own>a"));
        p.scene();
        p.read(&"<x-own>b".repeat(15_000));
        // Made again for each that is around it, that is a hundred million.
        let begun = std::time::Instant::now();
        p.scene();
        assert!(begun.elapsed().as_secs() < 4, "{of}");
    }
}
#[test]
fn a_look_for_the_first_screen_gives_way_and_goes_on_where_it_was() {
    let html = "<p>some <b>words</b> <i>of it</i>".repeat(200);
    let whole = page(&html).scene().expect("a page");
    let start = "<!DOCTYPE html><style>body { margin: 0 }</style>";
    let mut p = beginning(&format!("{start}{html}"));
    let asked = Rc::new(std::cell::Cell::new(0));
    let asks = asked.clone();
    p.vm.set_pulse(Some(Rc::new(move || {
        asks.set(asks.get() + 1);
        asks.get() % 300 == 0
    })));
    p.vm.set_pulse_always(true);
    let mut looks = 1;
    while !p.first_screen() {
        looks += 1;
        assert!(looks < 100, "it begins anew each time");
    }
    assert!(looks > 2, "{looks}");
    p.vm.set_pulse(None);
    p.end();
    let scene = p.scene().expect("the same page");
    assert_eq!(scene.items.len(), whole.items.len());
}
#[test]
fn a_frame_without_scripts_gives_way_and_is_drawn_later() {
    let mut p = page(
        "<div id=d></div><script>const told = [];
         new ResizeObserver(() => told.push(d.offsetHeight > 0)).observe(d)</script>",
    );
    let second = std::time::Duration::from_secs(1);
    p.run(second);
    says(
        &mut p,
        "d.innerHTML = '<p>some <b>words</b>'.repeat(300); told.length = 0",
    );
    let left = Rc::new(std::cell::Cell::new(20));
    let less = left.clone();
    p.vm.set_pulse(Some(Rc::new(move || {
        less.set(less.get() - 1);
        less.get() == 0
    })));
    p.vm.set_pulse_always(true);
    while left.get() > 0 {
        p.step(std::time::Duration::ZERO);
    }
    p.vm.set_pulse(None);
    assert_eq!(says(&mut p, "told.length"), "0");
    p.run(second);
    assert_eq!(says(&mut p, "told.join()"), "true");
}

#[test]
fn whoever_wants_the_page_back_gets_it_while_quotes_are_counted_too() {
    let mut p = page(&"<p><q>some</q> words".repeat(400));
    assert!(p.scene().is_some());
    let mut most = 0;
    for first in 1..60 {
        let turn = "document.body.style.color = document.body.style.color == 'red' ? '' : 'red'";
        says(&mut p, turn);
        let asked = Rc::new(std::cell::Cell::new(0));
        let asks = asked.clone();
        let from = first * 40;
        p.scene_unless(Rc::new(move || {
            asks.set(asks.get() + 1);
            asks.get() >= from
        }));
        most = most.max(asked.get() - from);
    }
    // Each of 800 elements would ask again if nobody stopped at the first yes.
    assert!(most < 30, "{most}");
    assert!(p.scene().is_some());
}
#[test]
fn what_is_moved_into_something_hidden_has_no_box_though_the_window_changes_too() {
    let moves = [
        "none.moveBefore(it, null)",
        "around.moveBefore(it, null); it.offsetTop; none.moveBefore(around, null)",
        "around.moveBefore(it, null); none.moveBefore(around, null)",
        "none.moveBefore(around, null); around.moveBefore(it, null)",
        "field.moveBefore(it, null)",
        "host.attachShadow({ mode: 'open' }); host.style.display = 'none'",
        "host.attachShadow({ mode: 'open' }); host.parentNode.style.display = 'none'",
    ];
    for how in moves {
        for resizes in [false, true] {
            let mut p = page(
                "<style>@media (width > 600px) { p { color: red } }</style>
                 <div id=none style='display:none'></div><select id=field></select>
                 <div><div id=around></div><div id=host><p id=it>text</p></div></div>",
            );
            let look = "it.getClientRects().length";
            assert_eq!(says(&mut p, look), "1");
            says(&mut p, how);
            if resizes {
                p.resize(700, 600, 1.0);
            }
            assert_eq!(says(&mut p, look), "0", "{how}, {resizes}");
        }
    }
}
#[test]
fn what_goes_to_a_slot_that_is_hidden_has_no_box() {
    for resizes in [false, true] {
        let mut p = page(
            "<style>@media (width > 600px) { p { color: red } }</style><div id=host>
             <template shadowrootmode=open><slot name=a></slot><div style='display:none'>
             <slot name=b></slot></div></template><p id=it slot=a>text</p></div>",
        );
        let look = "it.getClientRects().length";
        assert_eq!(says(&mut p, look), "1");
        says(&mut p, "it.slot = 'b'");
        if resizes {
            p.resize(700, 600, 1.0);
        }
        assert_eq!(says(&mut p, look), "0", "{resizes}");
        says(&mut p, "it.slot = 'a'");
        assert_eq!(says(&mut p, look), "1", "{resizes}");
    }
}

#[test]
fn a_page_hears_whether_it_is_touched_or_pointed_at_with_a_mouse() {
    let asks = "[matchMedia('(any-pointer: coarse)').matches,
        matchMedia('(pointer: fine) and (hover: hover) and (any-hover)').matches,
        matchMedia('(update: fast)').matches,
        'ontouchstart' in window, 'ontouchstart' in document.body, 'onclick' in window,
        navigator.maxTouchPoints, navigator.platform].join()";
    let on = |desk, platform: &str| {
        let options = Options {
            desk,
            platform: platform.into(),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/page", options, net);
        p.read("<!DOCTYPE html><body>");
        p.end();
        says(&mut p, asks)
    };
    assert_eq!(
        on(false, "Some reader"),
        "true,false,false,true,true,true,1,Some reader"
    );
    assert_eq!(on(true, "Desk"), "false,true,true,false,false,true,0,Desk");
}

#[test]
fn going_back_within_a_page_leads_to_where_the_reader_was() {
    let mut p = page(
        "<div style='height:3000px'>a</div><h2 id=far>b</h2><div style='height:3000px'>c</div>
         <script>onpopstate = () => window.heard = scrollY</script>",
    );
    says(&mut p, "scrollTo(0, 700)");
    says(&mut p, "history.pushState(null, '', '#far')");
    says(&mut p, "far.scrollIntoView()");
    let far: f64 = says(&mut p, "scrollY").parse().unwrap();
    assert!(far > 2900.0, "{far}");
    says(&mut p, "scrollBy(0, 200)");
    p.act(|vm| crate::location::travel(vm, -1));
    assert_eq!(says(&mut p, "[scrollY, location.hash].join()"), "700,");
    // A listener hears of it first, and can still see where the reader was.
    assert_eq!(says(&mut p, "heard"), (far + 200.0).to_string());
    p.act(|vm| crate::location::travel(vm, 1));
    assert_eq!(says(&mut p, "scrollY"), (far + 200.0).to_string());
    // A page may see to it by itself, for each place that it says so in.
    says(&mut p, "history.scrollRestoration = 'manual'");
    p.act(|vm| crate::location::travel(vm, -1));
    let now = "[scrollY, history.scrollRestoration].join()";
    assert_eq!(says(&mut p, now), "700,auto");
    p.act(|vm| crate::location::travel(vm, 1));
    assert_eq!(says(&mut p, now), "700,manual");
}

#[test]
fn a_box_that_was_scrolled_rests_at_a_place_its_page_names_and_stays_there() {
    let mut p = page(
        "<style>#d { width: 100px; height: 100px; overflow: auto; scroll-snap-type: y mandatory }
         i { display: block; height: 100px; scroll-snap-align: start }</style>
         <div id=d><i id=a></i><i></i><i></i><i></i></div>",
    );
    assert_eq!(says(&mut p, "d.scrollTop = 70; d.scrollTop + ''"), "100");
    // However small a step is, it leads on.
    assert_eq!(says(&mut p, "d.scrollBy(0, 5); d.scrollTop + ''"), "200");
    // What it rests at moves along.
    says(&mut p, "a.style.height = '150px'");
    p.scene();
    assert_eq!(says(&mut p, "d.scrollTop + ''"), "250");
}
#[test]
fn only_pages_from_before_the_standards_may_leave_out_units() {
    let body = "<style>#a { width: 50; color: a1b2c3 } @media all {}</style>
        <p id=a style='height: 20'></p><script>
        const s = document.styleSheets[document.styleSheets.length - 1];
        s.insertRule('#a { padding-left: 7 }', 0);
        s.cssRules[s.cssRules.length - 1].insertRule('#a { padding-right: 9 }', 0);
        const c = getComputedStyle(a);
        var all = [c.width, c.color, c.height, c.paddingLeft, c.paddingRight].join(' ');
        </script>";
    let mut old = page_as_is(body);
    let all = "50px rgb(161, 178, 195) 20px 7px 9px";
    assert_eq!(says(&mut old, "all"), all);
    let mut new = page(body);
    assert_eq!(says(&mut new, "all"), "500px rgb(0, 0, 0) 0px 0px 0px");
}
#[test]
fn a_page_is_dark_when_a_meta_element_says_so_and_as_long_as_it_is_there() {
    let mut p = page(
        "<meta id=m name=color-scheme content=dark>
         <p id=a style='color: light-dark(rgb(1, 1, 1), rgb(2, 2, 2))'></p>",
    );
    let color = "getComputedStyle(a).color";
    assert_eq!(says(&mut p, color), "rgb(2, 2, 2)");
    says(&mut p, "m.content = 'light'");
    assert_eq!(says(&mut p, color), "rgb(1, 1, 1)");
    says(&mut p, "m.content = 'dark'; m.remove()");
    assert_eq!(says(&mut p, color), "rgb(1, 1, 1)");
}
#[test]
fn a_page_learns_when_something_of_it_was_drawn_first() {
    let script = "performance.getEntriesByType('paint').map(e => e.name).join()";
    let mut p = page("<p>a</p>");
    p.run(std::time::Duration::from_millis(100));
    let all = "first-paint,first-contentful-paint";
    assert_eq!(says(&mut p, script), all);
    let mut empty = page("<p></p>");
    empty.run(std::time::Duration::from_millis(100));
    assert_eq!(says(&mut empty, script), "");
}
#[test]
fn colours_are_the_first_paint_and_only_what_can_be_seen_is_content() {
    use crate::glide_tests::page_of as drawn;
    let script = "performance.getEntriesByType('paint').map(e => e.name).join()";
    let wait = "new PerformanceObserver(() => 0).observe({type: 'paint'})";
    let after = |p: &mut LivePage, change: &str| {
        says(p, wait);
        says(p, change);
        p.run(std::time::Duration::from_millis(100));
        says(p, script)
    };
    let mut p = drawn(
        "<style>p { width: 9px; height: 9px } #c { background: red }
        .out { position: absolute; left: -99px } .off { opacity: 0 }</style>
        <p id=a class=out>a</p><div class=off><p>b</p></div><p id=c hidden></p>
        <svg><defs><rect id=r width=9 height=9 /></defs></svg>",
        true,
    );
    assert_eq!(after(&mut p, "0"), "");
    assert_eq!(after(&mut p, "c.hidden = false"), "first-paint");
    let both = "first-paint,first-contentful-paint";
    assert_eq!(after(&mut p, "a.className = ''"), both);
    let ways = [
        "document.querySelector('.off').className = ''",
        "document.querySelector('defs').after(r)",
        "document.querySelector('input').value = 'x'",
        "document.head.insertAdjacentHTML('beforeend', '<style>#c::after { content: \"x\" }</style>');
         c.hidden = false",
    ];
    for way in ways {
        let mut p = drawn(
            "<style>p { width: 9px; height: 9px } .off { opacity: 0 }</style>
            <div class=off><p>b</p></div><p id=c hidden></p>
            <svg width=9 height=9><defs><rect id=r width=9 height=9 /></defs></svg><input>",
            true,
        );
        // The field itself is there to be seen, and has nothing in it.
        assert_eq!(after(&mut p, "0"), "first-paint", "{way}");
        assert_eq!(after(&mut p, way), both, "{way}");
    }
}

#[test]
fn a_link_intercepted_from_a_script_added_on_click_creates_one_back_step() {
    let mut p = page(
        r#"<button id=go>Go</button><script>
        var log = [], last;
        navigation.addEventListener("navigate", e => {
          last = e;
          log.push(e.navigationType, e.destination.url);
          e.intercept({ handler: () => log.push(location.search) });
        });
        go.onclick = () => {
          const script = document.createElement("script");
          script.textContent = 'location.href = "?foo"';
          document.body.append(script);
        };
        </script>"#,
    );
    let go = node(&mut p, "go");
    p.tap(go);
    assert_eq!(
        says(&mut p, "log.join()"),
        "push,https://a.test/page?foo,?foo"
    );
    assert_eq!(
        says(&mut p, "[history.length,navigation.canGoBack].join()"),
        "2,true"
    );
    assert!(!p.asks().iter().any(|a| matches!(a, Ask::Go(_))));
    assert_eq!(
        says(&mut p, "try { last.intercept() } catch(e) { e.name }"),
        "InvalidStateError"
    );
    assert_eq!(p.act(|vm| crate::location::travel(vm, -1)), Some(0));
    assert_eq!(
        says(&mut p, "[location.href,navigation.canGoForward].join()"),
        "https://a.test/page,true"
    );
}

#[test]
fn a_navigation_cannot_claim_another_sites_url() {
    let mut p = page(
        r#"<a id=away href="https://b.test/away">Go</a><script>
        var result;
        navigation.addEventListener("navigate", e => {
          try { e.intercept() } catch (x) { result = [e.canIntercept, x.name].join() }
        });
        </script>"#,
    );
    let away = node(&mut p, "away");
    p.tap(away);
    assert_eq!(says(&mut p, "result"), "false,SecurityError");
    assert_eq!(says(&mut p, "location.href"), "https://a.test/page");
    assert!(p
        .asks()
        .iter()
        .any(|a| matches!(a, Ask::Go(nav) if nav.url == "https://b.test/away")));
}
