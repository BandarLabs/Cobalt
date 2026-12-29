//! Tests of animations that go by scrolling.

use crate::glide_tests::{page_of, say};
use crate::LivePage;
use std::time::Duration;

/// A box of 100 with 500 in it, the third part of which is `#b`.
const PARTS: &str = "<style>body { margin: 0 } p { margin: 0; height: 100px }
    @keyframes go { from { margin-left: 0px } to { margin-left: 100px } }
    #s { height: 100px; overflow: auto }</style>
    <div id=s><p id=a><p><p id=b><p><p></div>
    <script>const at = e => getComputedStyle(e).marginLeft;</script>";

fn page_with(style: &str) -> LivePage {
    page_of(&format!("{PARTS}<style>{style}</style>"), true)
}
/// Scrolls the box there and lets a frame go by.
fn scrolled(p: &mut LivePage, to: i32) {
    say(p, &format!("s.scrollTop = {to}"));
    frame(p);
}
fn frame(p: &mut LivePage) {
    say(
        p,
        "var is_drawn = false; requestAnimationFrame(() => is_drawn = true); 0",
    );
    for _ in 0..200 {
        p.run(Duration::from_millis(10));
        if say(p, "is_drawn") == "true" {
            break;
        }
    }
    p.run(Duration::from_millis(10));
}

#[test]
fn an_animation_goes_as_far_as_the_box_around_it_is_scrolled() {
    let mut p = page_with("#a { animation: go linear; animation-timeline: scroll() }");
    let mut seen = Vec::new();
    for to in [0, 100, 300, 200] {
        scrolled(&mut p, to);
        seen.push(say(&mut p, "at(a) + ' ' + a.getBoundingClientRect().left"));
    }
    assert_eq!(seen, ["0px 0", "25px 25", "75px 75", "50px 50"]);
}
#[test]
fn an_element_can_go_by_its_own_way_through_what_scrolls() {
    let style = "#b { animation: go linear both; animation-timeline: view() }";
    let mut p = page_with(style);
    // It comes in at 100 and is gone at 300.
    let mut seen = Vec::new();
    for to in [50, 150, 200, 400] {
        scrolled(&mut p, to);
        seen.push(say(&mut p, "at(b)"));
    }
    assert_eq!(seen, ["0px", "25px", "50px", "100px"]);
    say(&mut p, "b.style.animationRange = 'exit 0% exit 50%'");
    for (to, is) in [(200, "0px"), (225, "50px"), (250, "100px")] {
        scrolled(&mut p, to);
        assert_eq!(say(&mut p, "at(b)"), is, "{to}");
    }
}
#[test]
fn a_name_of_a_timeline_is_known_in_all_of_the_page_unless_a_scope_keeps_it() {
    let style = "#s { scroll-timeline: --one } #b, h1 { animation: go linear both;
        animation-timeline: --one } h1 { margin: 0 }";
    let mut p = page_with(style);
    say(
        &mut p,
        "document.body.insertAdjacentHTML('beforeend', '<h1 id=out>x</h1>')",
    );
    scrolled(&mut p, 100);
    let script = "at(b) + ' ' + at(out) + ' ' + b.getAnimations()[0].timeline.source.id";
    assert_eq!(say(&mut p, script), "25px 25px s");
    say(&mut p, "s.style.timelineScope = '--one'");
    frame(&mut p);
    assert_eq!(say(&mut p, "at(b) + ' ' + at(out)"), "25px 0px");
}
#[test]
fn keyframes_can_name_a_part_of_the_way() {
    let style = "@keyframes by { entry 0% { margin-left: 0px } entry 100% { margin-left: 80px }
        exit 0% { margin-left: 80px } exit 100% { margin-left: 0px } }
        #b { animation: by linear both; animation-timeline: view() }";
    let mut p = page_with(style);
    let mut seen = Vec::new();
    for to in [150, 200, 250] {
        scrolled(&mut p, to);
        seen.push(say(&mut p, "at(b)"));
    }
    assert_eq!(seen, ["40px", "80px", "40px"]);
    let script = "b.getAnimations()[0].effect.getKeyframes()
        .map(k => k.offset.rangeName + k.computedOffset).join()";
    assert_eq!(say(&mut p, script), "entry0,entry0.5,exit0.5,exit1");
}
#[test]
fn a_program_that_shows_no_movement_paints_the_same_wherever_it_is_scrolled() {
    let style = "#a { animation: go linear; animation-timeline: scroll() }";
    let mut p = page_of(&format!("{PARTS}<style>{style}</style>"), false);
    let left = "a.getBoundingClientRect().left";
    let before = say(&mut p, left);
    scrolled(&mut p, 200);
    assert_eq!(say(&mut p, left), before);
}
#[test]
fn scripts_make_timelines_of_what_scrolls_and_animate_by_them() {
    let mut p = page_with("");
    let script = "var t = new ScrollTimeline({source: s}), v = new ViewTimeline({subject: b});
        var one = a.animate({marginLeft: ['0px', '100px']}, {timeline: t, fill: 'both'});
        [t.axis, t.duration, v.source.id, v.subject.id, one.currentTime, one.pending].join()";
    assert_eq!(say(&mut p, script), "block,100%,s,b,,true");
    scrolled(&mut p, 100);
    let told = "[t.currentTime, v.currentTime, v.startOffset, v.endOffset, one.playState,
        one.currentTime, one.startTime, at(a)].join()";
    assert_eq!(say(&mut p, told), "25%,0%,100px,300px,running,25%,0%,25px");
}
#[test]
fn an_animation_is_over_and_under_way_again_as_one_scrolls() {
    let mut p = page_with("#b { animation: go linear; animation-timeline: view() }");
    let script = "var told = []; for (const k of ['start', 'end'])
        b.addEventListener('animation' + k, () => told.push(k)); 0";
    say(&mut p, script);
    for to in [150, 350, 200, 0] {
        scrolled(&mut p, to);
    }
    assert_eq!(say(&mut p, "told.join()"), "start,end,start,end");
}
#[test]
fn what_scripts_say_of_a_range_is_checked_and_told_as_they_said_it() {
    let mut p = page_with("");
    let script = "const v = new ViewTimeline({subject: b}), e = b.animate(null, {timeline: v});
        const told = r => { try { e.rangeStart = r } catch (x) { return x.name }
            const s = e.rangeStart; return s.rangeName ? s.rangeName + ' ' + s.offset : s };
        ['normal', 'contain', 'scroll 10%', 'exit calc(60% + 40%)', 'entry calc(10% + 1in)', 'entry 1em',
            {rangeName: 'entry', offset: CSS.px(-20)}, {rangeName: 'none', offset: CSS.px(1)},
            'nothing 10%'].map(told).join('|')";
    assert_eq!(
        say(&mut p, script),
        "normal|contain 0%|scroll 10%|exit 100%|entry calc(10% + 96px)|TypeError|entry -20px|\
         TypeError|TypeError"
    );
}
#[test]
fn another_range_brings_an_animation_to_where_it_is_on_that() {
    let mut p = page_with("#b { animation: go linear both; animation-timeline: view() }");
    scrolled(&mut p, 250);
    let script = "var one = b.getAnimations()[0];
        [one.playState, one.currentTime].join()";
    assert_eq!(say(&mut p, script), "running,75%");
    say(
        &mut p,
        "one.rangeStart = 'entry 0%'; one.rangeEnd = 'entry 100%'",
    );
    frame(&mut p);
    let script = "[one.playState, one.currentTime, at(b)].join()";
    assert_eq!(say(&mut p, script), "finished,50%,100px");
}
#[test]
fn times_that_a_script_has_given_an_animation_are_not_for_the_style_to_say_again() {
    let mut p = page_with("#b { animation: go linear forwards; animation-timeline: view() }");
    scrolled(&mut p, 350);
    let script = "const e = b.getAnimations()[0].effect; const out = [at(b)];
        e.updateTiming({fill: 'none'}); out.push(at(b)); b.style.animationDelay = '0s';
        out.push(at(b), e.getTiming().fill); out.join()";
    assert_eq!(say(&mut p, script), "100px,0px,0px,none");
}
#[test]
fn styles_tell_timelines_and_ranges_in_their_shortest_form() {
    let mut p = page_with("");
    let script = "const told = (name, v) => { b.style.cssText = ''; b.style[name] = v; return b.style[name] };
        [['animationTimeline', 'scroll(block nearest), view(block auto)'],
         ['animationTimeline', 'scroll(root inline)'], ['animationTimeline', 'view(x 10px 10px)'],
         ['animationRange', 'entry 0% entry 100%'], ['animationRange', 'contain 10% cover 20%'],
         ['scrollTimeline', '--a block, --b x'], ['viewTimeline', '--a y 1px 1px'],
         ['animationRange', 'above 10%']].map(x => told(...x)).join('|')";
    assert_eq!(
        say(&mut p, script),
        "scroll(), view()|scroll(root inline)|view(x 10px)|entry|contain 10% cover 20%|\
         --a, --b x|--a y 1px|"
    );
}
#[test]
fn room_that_a_box_keeps_free_can_be_said_as_a_sum() {
    let mut p = page_with("#s { font-size: 10px; scroll-padding-top: calc(10% + 1em) }");
    assert_eq!(say(&mut p, "b.scrollIntoView(); s.scrollTop"), "180");
}
