//! Tests of the buttons that scroll something and the marks that lead into it.

use crate::glide_tests::{page_of, say};
use crate::{ui, LivePage};
use std::time::Duration;

const BOX: &str = "<style>
    body { margin: 0 }
    #s { width: 100px; height: 100px; overflow: hidden }
    #s p { margin: 0; height: 100px }
    </style>";
const ROWS: &str = "<div id=s><p id=a></p><p id=b></p><p id=c></p></div>";

fn press(p: &mut LivePage, at: (f64, f64)) {
    p.act(|vm| {
        let n = crate::geometry::hit(vm, None, at).expect("something is there");
        ui::click(vm, n, at)
    })
    .expect("the mouse is heard");
    p.run(Duration::from_millis(50));
}

#[test]
fn a_button_beside_a_box_scrolls_it_until_there_is_nothing_more() {
    let html = format!(
        "{BOX}<style>
        #s::scroll-button(*) {{ display: block; width: 40px; height: 20px; color: red }}
        #s::scroll-button(up) {{ content: 'up' }}
        #s::scroll-button(block-end) {{ content: 'down' }}
        #s::scroll-button(*):disabled {{ color: blue }}</style>{ROWS}"
    );
    let mut p = page_of(&html, false);
    let color = |p: &mut LivePage, side: &str| {
        say(
            p,
            &format!("getComputedStyle(s, '::scroll-button({side})').color"),
        )
    };
    assert_eq!(color(&mut p, "up"), "rgb(0, 0, 255)");
    assert_eq!(color(&mut p, "down"), "rgb(255, 0, 0)");
    assert_eq!(say(&mut p, "document.body.offsetHeight"), "140");
    // The upper one is the first of them, and leads nowhere yet.
    press(&mut p, (10.0, 110.0));
    assert_eq!(say(&mut p, "s.scrollTop"), "0");
    press(&mut p, (10.0, 130.0));
    assert_eq!(say(&mut p, "s.scrollTop"), "85");
    assert_eq!(color(&mut p, "up"), "rgb(255, 0, 0)");
    press(&mut p, (10.0, 130.0));
    press(&mut p, (10.0, 130.0));
    assert_eq!(say(&mut p, "s.scrollTop"), "200");
    assert_eq!(color(&mut p, "down"), "rgb(0, 0, 255)");
}
#[test]
fn marks_stand_in_a_group_beside_the_box_and_lead_to_their_elements() {
    let html = format!(
        "{BOX}<style>
        #s {{ scroll-marker-group: after }}
        #s::scroll-marker-group {{ display: flex; height: 30px }}
        p::scroll-marker {{ content: ''; width: 20px; height: 20px; color: red }}
        p::scroll-marker:target-current {{ color: green }}</style>{ROWS}"
    );
    let mut p = page_of(&html, false);
    let colors = "[a, b, c].map(e => getComputedStyle(e, '::scroll-marker').color === \
        'rgb(0, 128, 0)').join()";
    assert_eq!(say(&mut p, colors), "true,false,false");
    assert_eq!(say(&mut p, "document.body.offsetHeight"), "130");
    press(&mut p, (50.0, 110.0));
    assert_eq!(say(&mut p, "s.scrollTop"), "200");
    assert_eq!(say(&mut p, colors), "false,false,true");
    say(&mut p, "s.scrollTop = 90");
    p.run(Duration::from_millis(50));
    assert_eq!(say(&mut p, colors), "false,true,false");
}
#[test]
fn a_group_without_its_property_is_not_made() {
    let html = format!(
        "{BOX}<style>#s::scroll-marker-group {{ height: 30px }}
        p::scroll-marker {{ content: 'x' }}</style>{ROWS}"
    );
    let mut p = page_of(&html, false);
    assert_eq!(say(&mut p, "document.body.offsetHeight"), "100");
    say(&mut p, "s.style.scrollMarkerGroup = 'before'");
    assert_eq!(say(&mut p, "document.body.offsetHeight"), "130");
    say(&mut p, "s.style.scrollMarkerGroup = 'none'");
    assert_eq!(say(&mut p, "document.body.offsetHeight"), "100");
}
#[test]
fn the_link_to_what_is_seen_is_the_current_one_in_its_group() {
    let html = format!(
        "{BOX}<style>#g {{ scroll-target-group: auto }}
        a:target-current {{ color: green }} a:target-before {{ color: red }}</style>
        <div id=g><a id=x href='#a'>a</a><a id=y href='#b'>b</a></div>{ROWS}"
    );
    let mut p = page_of(&html, false);
    let colors = "[x, y].map(e => getComputedStyle(e).color).join(' ')";
    assert!(say(&mut p, colors).starts_with("rgb(0, 128, 0) "));
    say(&mut p, "s.scrollTop = 100");
    p.run(Duration::from_millis(50));
    assert_eq!(say(&mut p, colors), "rgb(255, 0, 0) rgb(0, 128, 0)");
}
