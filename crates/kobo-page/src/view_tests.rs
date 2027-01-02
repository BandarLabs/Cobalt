//! What scripts are told of sizes and places, and of when they change.

use crate::live::{LivePage, Options};
use std::rc::Rc;
use std::time::Duration;

fn page_of(html: &str) -> LivePage {
    let options = Options {
        width: 800,
        height: 600,
        fonts: Some(Rc::new(kobo_flow::Average)),
        frame: Duration::from_millis(1),
        ..Options::default()
    };
    let net = Box::new(crate::net::Offline::new());
    let mut p = LivePage::new("https://example.com/", options, net);
    p.read("<!doctype html><style>body { margin: 0 }</style>");
    p.read(html);
    p.end();
    p.run(Duration::from_millis(50));
    p
}
#[track_caller]
fn says(p: &mut LivePage, ask: &str, answer: &str) {
    assert_eq!(p.eval(ask).as_deref(), Ok(answer), "{ask}");
}

#[test]
fn an_enlarged_element_tells_its_sizes_as_its_style_says_them() {
    let mut p = page_of(
        "<div style='zoom:2'><div id=a style='zoom:1.5;width:40px;height:20px;overflow:auto'>
        <div style='height:100px'></div></div></div>",
    );
    says(&mut p, "a.currentCSSZoom", "3");
    says(
        &mut p,
        "[a.offsetWidth, a.clientHeight, a.scrollHeight].join()",
        "40,20,100",
    );
    says(&mut p, "a.getBoundingClientRect().width", "120");
    says(&mut p, "a.scrollTop = 30; a.scrollTop", "30");
}
#[test]
fn the_scroll_parent_is_the_next_box_around_that_scrolls_an_element() {
    let mut p = page_of(
        "<div id=s style='overflow:auto;height:50px'><p id=a>x
        <b id=f style='position:fixed'>y</b><i id=h style='display:none'>z</i></div>",
    );
    says(&mut p, "a.scrollParent().id", "s");
    says(
        &mut p,
        "s.scrollParent() === document.scrollingElement",
        "true",
    );
    says(&mut p, "f.scrollParent()", "null");
    says(&mut p, "h.scrollParent()", "null");
}
#[test]
fn an_observer_of_a_part_of_a_drawing_hears_where_that_is() {
    let mut p = page_of(
        "<svg width=200 height=200 style='display:block'><rect id=a x=10 y=20 width=30 height=40 /></svg>
        <script>let e; new IntersectionObserver(all => e = all[0]).observe(a)</script>",
    );
    let ask =
        "const r = e.boundingClientRect; [r.x, r.y, r.width, r.height, e.isIntersecting].join()";
    says(&mut p, ask, "10,20,30,40,true");
}
#[test]
fn less_of_a_target_than_was_asked_for_does_not_count_as_in_sight() {
    let mut p = page_of(
        "<div id=s style='height:100px;overflow:hidden'><div style='height:80px'></div>
        <div id=a style='height:100px;width:100px'></div></div>
        <script>let e; const o = { root: s, threshold: 0.5 };
        new IntersectionObserver(all => e = all.at(-1), o).observe(a)</script>",
    );
    says(
        &mut p,
        "[e.isIntersecting, e.intersectionRatio].join()",
        "false,0.2",
    );
    p.eval("s.scrollTop = 40").expect("it scrolls");
    p.run(Duration::from_millis(50));
    says(
        &mut p,
        "[e.isIntersecting, e.intersectionRatio].join()",
        "true,0.6",
    );
}
#[test]
fn a_clip_path_around_a_target_takes_it_out_of_sight() {
    let mut p = page_of(
        "<div id=s style='width:100px;height:100px;clip-path:inset(20px)'>
        <div id=a style='width:100px;height:100px'></div></div>
        <script>let e; new IntersectionObserver(all => e = all.at(-1)).observe(a)</script>",
    );
    let ask = "const r = () => [e.intersectionRect.x, e.intersectionRect.width, e.isIntersecting].join(); r()";
    says(&mut p, ask, "20,60,true");
    p.eval("s.style.clipPath = 'inset(1000px)'")
        .expect("it is set");
    p.run(Duration::from_millis(50));
    says(&mut p, "r()", "0,0,false");
}
#[test]
fn a_target_without_a_box_is_told_with_nothing_but_noughts() {
    let mut p = page_of(
        "<p id=a hidden>x</p>
        <script>let e; new IntersectionObserver(all => e = all[0]).observe(a)</script>",
    );
    says(
        &mut p,
        "[e.rootBounds.width, e.isIntersecting].join()",
        "0,false",
    );
}
#[test]
fn a_part_of_a_drawing_tells_its_size_to_those_who_wait_for_another() {
    let mut p = page_of(
        "<svg width=200 height=200><rect id=a width=30 height=40 /></svg>
        <script>const all = [];
        new ResizeObserver(es => all.push(es[0].contentRect.width)).observe(a)</script>",
    );
    p.eval("a.setAttribute('width', 50)").expect("it is set");
    p.run(Duration::from_millis(50));
    says(&mut p, "all.join()", "30,50");
}
#[test]
fn a_text_that_lies_over_a_box_is_found_before_it_and_only_if_one_is_asked_for() {
    let mut p = page_of(
        "<div id=o><div id=i style='width:100px;height:100px;margin-bottom:-100px'></div>
        Hello</div><ul style='margin:0;padding-left:40px'><li id=l>x</ul>",
    );
    says(&mut p, "document.elementFromPoint(1, 1).id", "o");
    says(&mut p, "document.elementsFromPoint(1, 1)[0].id", "i");
    let ask = "const r = l.getBoundingClientRect();
        document.elementFromPoint(r.x - 5, r.y + r.height / 2).id";
    says(&mut p, ask, "l");
}
