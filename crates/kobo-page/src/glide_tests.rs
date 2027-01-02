//! Tests of what is scrolled smoothly.

use crate::ask::Ask;
use crate::typing::{self, Key};
use crate::{LivePage, Options};
use std::rc::Rc;
use std::time::Duration;

const BOX: &str = "<style>body { margin: 0 } #s { height: 100px; overflow: auto }
    p { margin: 0; height: 100px }</style><div id=s><p>1</p><p>2</p><p>3</p><p>4</p><p>5</p></div>
    <script>const told = []; for (const k of ['scroll', 'scrollend']) s.addEventListener(k,
        () => told.at(-1) !== k && told.push(k))</script>";

pub fn page_of(html: &str, glides: bool) -> LivePage {
    let options = Options {
        book: Some(Rc::new(kobo_paint::FontBook::new())),
        frame: Duration::from_millis(5),
        glides,
        ..Options::default()
    };
    let net = Box::new(crate::net::Offline::new());
    let mut p = LivePage::new("https://example.org/", options, net);
    p.read(&format!("<!doctype html>{html}"));
    p.end();
    p.run(Duration::from_millis(50));
    p
}
pub fn say(p: &mut LivePage, script: &str) -> String {
    p.eval(script).unwrap_or_else(|e| e)
}
fn settle(p: &mut LivePage) {
    let end = std::time::Instant::now() + Duration::from_millis(700);
    while std::time::Instant::now() < end {
        p.run(Duration::from_millis(20));
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_smooth_scroll_is_there_at_once_where_nothing_is_seen_of_the_way() {
    let mut p = page_of(BOX, false);
    let script = "s.style.scrollBehavior = 'smooth'; s.scrollTo({top: 200, behavior: 'smooth'})
        .then(r => told.push(r.interrupted)); s.scrollTop";
    assert_eq!(say(&mut p, script), "200");
    p.run(Duration::from_millis(50));
    assert_eq!(say(&mut p, "told.join()"), "false,scroll,scrollend");
}
#[test]
fn a_smooth_scroll_takes_its_time_and_says_when_it_is_there() {
    let mut p = page_of(BOX, true);
    let script = "s.scrollTo({top: 200, behavior: 'smooth'})
        .then(r => is = s.scrollTop + ',' + r.interrupted); var is; s.scrollTop";
    assert_eq!(say(&mut p, script), "0");
    settle(&mut p);
    assert_eq!(
        say(&mut p, "is + ' ' + told.join()"),
        "200,false scroll,scrollend"
    );
    // The style of what is scrolled can ask for it too, and a script against it.
    let script = "s.style.scrollBehavior = 'smooth'; s.scrollTop = 0; const at = [s.scrollTop];
        s.scrollTo({top: 100, behavior: 'instant'}); at.push(s.scrollTop); at.join()";
    assert_eq!(say(&mut p, script), "200,100");
    settle(&mut p);
    assert_eq!(say(&mut p, "s.scrollTop"), "100");
}
#[test]
fn whoever_scrolls_something_later_has_the_last_word() {
    let mut p = page_of(BOX, true);
    let script = "s.scrollTo({top: 400, behavior: 'smooth'}).then(r => told.push(r.interrupted));
        s.scrollTop = 0; s.children[2].scrollIntoView({behavior: 'smooth'})
        .then(r => is = r.interrupted); var is; 0";
    say(&mut p, script);
    settle(&mut p);
    let all = say(&mut p, "told.join() + ' ' + is + s.scrollTop");
    assert_eq!(all, "true,scroll,scrollend false200");
}
#[test]
fn a_box_with_places_to_rest_at_glides_to_one() {
    let mut p = page_of(BOX, true);
    let script = "s.style.scrollSnapType = 'y mandatory';
        for (const c of s.children) c.style.scrollSnapAlign = 'start';
        s.scrollTo({top: 270, behavior: 'smooth'}); s.scrollTop";
    assert_eq!(say(&mut p, script), "0");
    settle(&mut p);
    assert_eq!(say(&mut p, "s.scrollTop"), "300");
    p.act(|vm| {
        let n = crate::geometry::hit(vm, None, (5.0, 10.0)).expect("a box");
        crate::boxes::scroll::by_wheel(vm, n, (0.0, -30.0));
        Ok(())
    });
    assert_eq!(say(&mut p, "told.length = 0, s.scrollTop"), "270");
    settle(&mut p);
    let all = say(&mut p, "told.join() + ' ' + s.scrollTop");
    assert_eq!(all, "scroll,scrollend 200");
}
#[test]
fn the_answers_of_the_program_do_not_hold_the_page_up_but_its_reader_does() {
    let html = "<style>body { margin: 0; height: 9000px }</style>";
    let on_the_way = |p: &mut LivePage| {
        say(p, "scrollTo({top: 4000, behavior: 'smooth'}); 0");
        loop {
            std::thread::sleep(Duration::from_millis(5));
            p.run(Duration::from_millis(10));
            let asked = p.asks().into_iter().rev().find_map(|a| match a {
                Ask::Scroll(_, y) => Some(y),
                _ => None,
            });
            if let Some(y) = asked.filter(|&y| y > 0) {
                return y;
            }
        }
    };
    let mut p = page_of(html, true);
    let y = on_the_way(&mut p);
    p.run(Duration::from_millis(20));
    p.scrolled_to(0.0, f64::from(y));
    settle(&mut p);
    assert_eq!(say(&mut p, "scrollY"), "4000");
    let mut p = page_of(html, true);
    let y = on_the_way(&mut p);
    p.scrolled_to(0.0, f64::from(y) + 3.0);
    settle(&mut p);
    assert_eq!(say(&mut p, "scrollY"), (y + 3).to_string());
}
#[test]
fn keys_that_nobody_wants_scroll_what_has_the_focus_and_then_what_is_around_it() {
    let html = "<style>body { margin: 0; height: 9000px } div { height: 80px; overflow: auto;
        width: 100px } p { margin: 0; height: 1000px; width: 1000px }</style>
        <div id=a tabindex=0><p></p></div><div id=b tabindex=0 style='overscroll-behavior: none'>
        <p></p></div>";
    let mut p = page_of(html, false);
    let mut press = |on: &str, keys: &[&str]| {
        say(&mut p, &format!("{on}.focus(); 0"));
        for key in keys {
            p.act(|vm| {
                let key = Key::named(key);
                assert!(typing::press(vm, &key, false)?, "the page leaves it");
                typing::scroll_by(vm, &key)
            });
        }
        say(
            &mut p,
            "[a.scrollLeft, a.scrollTop, b.scrollTop, scrollY].join()",
        )
    };
    assert_eq!(
        press("a", &["ArrowDown", "ArrowDown", "ArrowRight"]),
        "40,80,0,0"
    );
    assert_eq!(press("a", &["PageDown"]), "40,150,0,0");
    assert_eq!(press("a", &["End"]), "40,920,0,0");
    assert_eq!(press("a", &["ArrowDown"]), "40,920,0,40");
    assert_eq!(press("b", &["ArrowDown", "Home", "ArrowUp"]), "40,920,0,40");
}
#[test]
fn a_page_turned_by_a_key_leaves_out_nothing_that_could_be_read_at_once() {
    let html = "<style>body { margin: 0 } #s { height: 100px; overflow: auto;
        scroll-snap-type: y mandatory } p { margin: 0; scroll-snap-align: center }</style>
        <div id=s tabindex=0><p style='height: 90px'></p><p style='height: 30px'></p>
        <p style='height: 90px'></p><p style='height: 90px'></p></div>";
    let mut p = page_of(html, false);
    say(&mut p, "s.focus(); 0");
    let mut seen = Vec::new();
    for _ in 0..3 {
        p.act(|vm| typing::scroll_by(vm, &Key::named("PageDown")));
        seen.push(say(&mut p, "s.scrollTop"));
    }
    assert_eq!(seen, ["55", "115", "200"]);
}
#[test]
fn only_a_new_wish_of_the_styles_is_followed_smoothly() {
    let mut p = page_of(BOX, true);
    let script = "s.scrollTop = 160; s.style.scrollBehavior = 'smooth';
        for (const c of s.children) c.style.scrollSnapAlign = 'start';
        s.style.scrollSnapType = 'y mandatory'; s.scrollTop";
    assert_eq!(say(&mut p, script), "160");
    settle(&mut p);
    assert_eq!(say(&mut p, "s.scrollTop"), "200");
    // The boxes that it rests at move without being told.
    let script = "s.children[0].style.height = '50px'; s.scrollTop";
    assert_eq!(say(&mut p, script), "150");
}
#[test]
fn a_box_with_nothing_to_scroll_keeps_only_the_ways_that_its_style_says() {
    let html = "<style>body { margin: 0; height: 9000px; width: 9000px }
        div { height: 80px; width: 80px }</style>
        <div id=b style='overflow: hidden; overscroll-behavior-x: none'></div>";
    let mut p = page_of(html, false);
    let mut turn = |y: f64, by: (f64, f64)| {
        p.act(|vm| {
            let n = crate::geometry::hit(vm, None, (5.0, y)).expect("a box");
            crate::boxes::scroll::by_wheel(vm, n, by);
            Ok(())
        });
        say(
            &mut p,
            "var at = [scrollX, scrollY].join(); scrollTo(0, 0); at",
        )
    };
    assert_eq!(turn(10.0, (50.0, 0.0)), "0,0");
    assert_eq!(turn(10.0, (0.0, 50.0)), "0,50");
}
#[test]
fn writing_in_a_field_that_was_scrolled_away_brings_it_back() {
    let html = "<style>body { margin: 0; height: 9000px }</style><input id=i>";
    let mut p = page_of(html, false);
    say(&mut p, "i.focus(); scrollTo(0, 5000)");
    p.act(|vm| typing::key_down(vm, &Key::letter('a'), false));
    assert_eq!(say(&mut p, "i.value + scrollY"), "a0");
}
#[test]
fn of_several_things_that_a_box_rests_at_it_follows_the_one_with_the_focus() {
    let html = "<style>#s { width: 200px; height: 100px; overflow: hidden;
        scroll-snap-type: block mandatory } #s div { width: 100px; height: 100px; float: left }
        [tabindex] { scroll-snap-align: center }</style><div id=s><div></div><div></div>
        <div tabindex=0 id=a></div><div tabindex=0 id=b></div><div></div><div></div></div>";
    let mut p = page_of(html, false);
    for (on, at) in [("a", "100,200"), ("b", "100,300"), ("a", "100,200")] {
        let script = format!(
            "document.activeElement.blur(); s.style.width = '200px'; var at = s.scrollTop;
             {on}.focus(); s.style.width = '100px'; at + ',' + s.scrollTop"
        );
        assert_eq!(say(&mut p, &script), at, "{on} has the focus");
    }
}
#[test]
fn a_box_goes_after_what_it_rests_at_though_nobody_asks_where_it_is() {
    let html = "<style>#s { width: 200px; height: 100px; overflow: auto; position: relative;
        scroll-snap-type: y mandatory } #a { position: absolute; top: 0; height: 50px;
        width: 50px; scroll-snap-align: start }</style><div id=s><div id=a></div>
        <p style='height: 1000px'></p></div>";
    let mut p = page_of(html, true);
    let script = "s.addEventListener('scrollend', () => told = s.scrollTop); s.scrollTop; var told = ''; a.style.top = '10px'; 0";
    say(&mut p, script);
    p.run(Duration::from_millis(50));
    assert_eq!(say(&mut p, "told"), "10");
}
#[test]
fn a_shape_in_a_drawing_is_brought_into_view_like_any_other_element() {
    let html = "<style>body { margin: 0 }</style><svg width=100 height=9000>
        <rect id=r y=3000 width=10 height=10 /></svg>";
    let mut p = page_of(html, false);
    assert_eq!(say(&mut p, "r.scrollIntoView(); scrollY"), "3000");
}
#[test]
fn a_box_follows_the_first_of_two_things_as_they_are_laid_out() {
    let html = "<style>#s { width: 200px; height: 100px; overflow: auto; position: relative;
        scroll-snap-type: y mandatory } #s > div { position: absolute; top: 0; height: 50px;
        width: 50px; scroll-snap-align: start }</style><div id=s><div slot=a></div>
        <div slot=b id=b></div></div>";
    let mut p = page_of(html, true);
    let script = "s.attachShadow({mode: 'open'}).innerHTML = '<slot name=b></slot>\
        <slot name=a></slot><p style=\"height: 1000px\"></p>'; s.scrollTop;
        b.style.top = '10px'; s.scrollTop";
    assert_eq!(say(&mut p, script), "10");
}
#[test]
fn a_box_that_does_not_scroll_for_a_while_is_where_it_was_afterwards() {
    let mut p = page_of(BOX, true);
    let script = "s.scrollTop = 120; const out = [s.scrollTop]; s.style.overflow = 'visible';
        out.push(s.scrollTop); s.style.overflow = 'auto'; out.push(s.scrollTop); out.join()";
    assert_eq!(say(&mut p, script), "120,0,120");
}
#[test]
fn a_box_whose_contents_are_left_out_for_a_while_is_where_it_was_afterwards() {
    let mut p = page_of(BOX, true);
    say(
        &mut p,
        "s.scrollTop = 120; s.style.contentVisibility = 'hidden'",
    );
    settle(&mut p);
    say(&mut p, "s.style.contentVisibility = ''");
    settle(&mut p);
    assert_eq!(say(&mut p, "s.scrollTop"), "120");
}

#[test]
fn a_pane_that_has_to_rest_finds_the_only_place_though_it_is_out_of_sight_both_ways() {
    let of = |how: &str| {
        let mut p = page_of(
            &format!(
                "<style>#s {{ width: 100px; height: 100px; overflow: hidden;
                scroll-snap-type: both {how} }} #a {{ width: 30px; padding: 110px }}
                #b {{ height: 30px; scroll-snap-align: start }}</style>
                <div id=s><div id=a><div id=b></div></div></div>"
            ),
            false,
        );
        say(&mut p, "[s.scrollLeft, s.scrollTop].join()")
    };
    assert_eq!(of("mandatory"), "110,110");
    assert_eq!(of("proximity"), "0,0");
}
#[test]
fn a_box_may_scroll_one_way_and_be_cut_off_the_other() {
    let mut p = page_of(
        "<div id=s style='width: 100px; height: 100px; overflow: auto clip'>
         <div style='width: 300px; height: 300px'></div></div>",
        false,
    );
    let script =
        "s.scrollTo(50, 60); [getComputedStyle(s).overflow, s.scrollLeft, s.scrollTop].join()";
    assert_eq!(say(&mut p, script), "auto clip,50,0");
}
