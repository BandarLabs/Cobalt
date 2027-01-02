use super::*;
use crate::live::{LivePage, Options};

fn page_of(html: &str) -> LivePage {
    let options = Options {
        width: 536,
        height: 600,
        book: Some(Rc::new(kobo_paint::FontBook::new())),
        ..Options::default()
    };
    let net = Box::new(crate::net::Offline::new());
    let mut p = LivePage::new("https://a.test/", options, net);
    let usual = "<!DOCTYPE html><style>body{margin:0}svg{display:block}</style>";
    p.read(&(usual.to_string() + html));
    p.end();
    p
}
fn says(p: &mut LivePage, script: &str) -> String {
    let said = p.eval(script).expect("it answers");
    said.trim_matches('"').to_string()
}
/// Where an element is seen, and how large.
fn seen(p: &mut LivePage, id: &str) -> String {
    let script = format!(
        "(() => {{ let r = document.getElementById('{id}').getBoundingClientRect(); \
         return [r.x, r.y, r.width, r.height].map(Math.round).join() }})()"
    );
    says(p, &script)
}

#[test]
fn a_foreign_object_in_a_definition_has_no_used_width() {
    let mut p = page_of(
        "<svg width=400 height=300><defs id=store><pattern><foreignObject id=f>\
         <div id=a></div></foreignObject></pattern></defs><g id=g></g></svg>",
    );
    let size = "const widths = () => [f,a].map(e => getComputedStyle(e).width).join(); widths()";
    assert_eq!(says(&mut p, size), "auto,auto");
    assert_eq!(says(&mut p, "f.style.width = '50%'; widths()"), "50%,auto");
    assert_eq!(
        says(&mut p, "f.style.height = '40px'; g.append(f); widths()"),
        "200px,200px"
    );
    assert_eq!(says(&mut p, "store.append(f); widths()"), "50%,auto");
}

#[test]
fn what_stands_in_a_drawing_is_laid_out_in_a_room_of_its_own() {
    let mut p = page_of(
        "<svg width=400 height=300><foreignObject id=f x=20 y=10 width=200 height=100>\
         <div id=a style='margin:6px 12px;height:30px'></div>\
         <div id=b style='height:50%;width:25%'></div></foreignObject></svg>",
    );
    assert_eq!(seen(&mut p, "f"), "20,10,200,100");
    assert_eq!(seen(&mut p, "a"), "32,16,176,30");
    assert_eq!(seen(&mut p, "b"), "20,52,50,50");
    assert_eq!(says(&mut p, "[a.offsetLeft, a.offsetTop].join()"), "12,6");
}
#[test]
fn it_goes_along_with_the_drawing() {
    let mut p = page_of(
        "<svg width=400 height=200 viewBox='0 0 200 100'><g transform='translate(10 5)'>\
         <foreignObject id=f x=20 y=10 width=50 height=40 transform='translate(3 4)'>\
         <div id=a style='width:20px;height:10px;margin-left:5px'></div></foreignObject></g></svg>",
    );
    assert_eq!(seen(&mut p, "f"), "66,38,100,80");
    assert_eq!(seen(&mut p, "a"), "76,38,40,20");
    // Its own sizes are those before that.
    assert_eq!(says(&mut p, "a.offsetWidth"), "20");
    says(
        &mut p,
        "f.setAttribute('x', 30), f.parentNode.setAttribute('transform', '')",
    );
    assert_eq!(seen(&mut p, "a"), "76,28,40,20");
    says(
        &mut p,
        "f.setAttribute('width', 10), a.style.width = 'auto'",
    );
    assert_eq!(seen(&mut p, "a"), "76,28,10,20");
}
#[test]
fn it_holds_what_is_placed_by_hand_in_it() {
    let mut p = page_of(
        "<svg width=400 height=300><foreignObject x=20 y=10 width=200 height=100>\
         <div id=a style='position:absolute;right:5px;top:7px;width:20px;height:10px'></div>\
         <div id=b style='position:fixed;left:5px;bottom:7px;width:20px;height:10px'></div>\
         </foreignObject></svg>",
    );
    assert_eq!(seen(&mut p, "a"), "195,17,20,10");
    assert_eq!(seen(&mut p, "b"), "25,93,20,10");
}
#[test]
fn one_may_stand_in_another() {
    let mut p = page_of(
        "<svg width=400 height=300><foreignObject x=20 y=10 width=200 height=100>\
         <svg width=100 height=50><foreignObject id=f x=7 y=8 width=50% height=20>\
         <p id=a style='margin:0;height:5px'></p></foreignObject></svg></foreignObject></svg>",
    );
    assert_eq!(seen(&mut p, "f"), "27,18,50,20");
    assert_eq!(seen(&mut p, "a"), "27,18,50,5");
}
#[test]
fn what_is_touched_in_a_drawing_goes_by_the_order_of_its_parts() {
    let mut p = page_of(
        "<svg id=s width=400 height=300><rect id=under width=100 height=100 />\
         <foreignObject id=f x=10 y=10 width=50 height=50><div id=a style='height:20px'></div>\
         </foreignObject><rect id=over x=10 y=10 width=10 height=100 /></svg>",
    );
    let mut at = |x: i32, y: i32| {
        let script = format!("document.elementsFromPoint({x}, {y}).map(e => e.id).join()");
        says(&mut p, &script)
    };
    assert!(at(30, 15).starts_with("a,f,under,s"), "{}", at(30, 15));
    assert!(at(30, 45).starts_with("f,under,s"), "{}", at(30, 45));
    assert!(at(15, 15).starts_with("over,a,f,under,s"), "{}", at(15, 15));
    assert!(at(80, 80).starts_with("under,s"), "{}", at(80, 80));
    let met = "window.met = []; for (const n of [a, f, s]) \
               n.addEventListener('click', e => met.push(n.id)); \
               document.elementFromPoint(30, 15).click(); met.join()";
    assert_eq!(says(&mut p, met), "a,f,s");
}
#[test]
fn what_is_in_it_may_ask_how_large_a_box_there_is() {
    let mut p = page_of(
        "<style>#k{container-type:inline-size}#a{height:1px}\
         @container (width > 150px){#a{height:9px}}</style>\
         <svg width=400 height=300><foreignObject id=f width=200 height=100>\
         <div id=k><div id=a></div></div></foreignObject></svg>",
    );
    assert_eq!(seen(&mut p, "a"), "0,0,200,9");
    says(&mut p, "f.setAttribute('width', 100)");
    assert_eq!(seen(&mut p, "a"), "0,0,100,1");
}
#[test]
fn it_may_come_and_go() {
    let mut p = page_of(
        "<svg id=s width=400 height=300><g id=g></g><defs id=d></defs></svg>\
         <template id=t><svg><foreignObject id=f x=4 y=5 width=60 height=70><b id=a \
         style='display:block'>x</b></foreignObject></svg></template>",
    );
    let add = "g.append(document.importNode(t.content.querySelector('foreignObject'), true)), 1";
    says(&mut p, add);
    assert!(seen(&mut p, "a").starts_with("4,5,60,"));
    // What is only kept there is not seen.
    says(&mut p, "d.append(document.getElementById('f')), 1");
    assert_eq!(seen(&mut p, "a"), "0,0,0,0");
    says(&mut p, "g.append(document.getElementById('f')), 1");
    assert!(seen(&mut p, "a").starts_with("4,5,60,"));
    says(&mut p, "g.style.display = 'none', 1");
    assert_eq!(seen(&mut p, "a"), "0,0,0,0");
    says(&mut p, "g.style.display = '', 1");
    assert!(seen(&mut p, "a").starts_with("4,5,60,"));
    says(&mut p, "document.getElementById('f').remove()");
    assert_eq!(
        says(&mut p, "document.getElementById('a') === null"),
        "true"
    );
}
#[test]
fn styles_of_the_drawing_reach_what_is_in_it() {
    let mut p = page_of(
        "<svg width=400 height=300><g id=g style='font-size:10px'><foreignObject width=200 \
         height=100><div id=a style='width:2em;height:1em'></div></foreignObject></g></svg>",
    );
    assert_eq!(seen(&mut p, "a"), "0,0,20,10");
    says(&mut p, "g.style.fontSize = '30px'");
    assert_eq!(seen(&mut p, "a"), "0,0,60,30");
}
#[test]
fn a_page_without_one_has_no_boxes_in_its_drawings() {
    let mut p = page_of("<svg id=s width=40 height=30><g><rect width=5 height=5 /></g></svg>");
    assert_eq!(seen(&mut p, "s"), "0,0,40,30");
    let p = page(&mut p.vm);
    assert!(!p.dom.foreign);
    let mut all = p.dom.descendants(p.main_doc());
    let svg = all.find(|&n| tag(&p.dom, n) == Some("svg"));
    let b = p.part_ref::<Boxes>().expect("it is laid out");
    let r = svg.and_then(|s| b.rec(s)).expect("the drawing has a box");
    assert!(r.id.is_some() && !r.open);
    assert!(b.docs.values().all(|d| d.foreign.is_empty()));
}
