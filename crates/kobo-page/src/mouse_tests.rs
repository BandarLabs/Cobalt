//! Tests of a mouse that marks text, moves sliders and carries things.

use crate::ui::{self, PointerKind};
use crate::{LivePage, Options};
use std::rc::Rc;
use std::time::Duration;

const BASE: &str = "<style>body { margin: 0; font: 16px/20px serif }
    div, p, input { margin: 0; display: block; height: 20px; width: 200px }</style>
    <script>const said = []; const say = e => said.push(e.type)</script>";

fn page_of(html: &str) -> LivePage {
    let options = Options {
        book: Some(Rc::new(kobo_paint::FontBook::new())),
        ..Options::default()
    };
    let net = Box::new(crate::net::Offline::new());
    let mut p = LivePage::new("https://example.org/", options, net);
    p.read(&format!("<!doctype html>{BASE}{html}"));
    p.end();
    p.run(Duration::from_millis(50));
    p
}
type At = (f64, f64);
/// The first button goes down at the first place and up at the last.
fn drag(p: &mut LivePage, places: &[At]) {
    p.act(|vm| {
        let id = ui::new_pointer(vm, PointerKind::Mouse);
        for (i, &at) in places.iter().enumerate() {
            let under = crate::geometry::hit(vm, None, at);
            ui::pointer_move(vm, id, under, at)?;
            if i == 0 {
                ui::pointer_down(vm, id, 0)?;
            }
        }
        ui::pointer_up(vm, id, 0)
    })
    .expect("the mouse is heard");
    p.run(Duration::from_millis(50));
}
fn say(p: &mut LivePage, script: &str) -> String {
    p.eval(script).unwrap_or_else(|e| e)
}

#[test]
fn text_is_marked_by_drawing_over_it_unless_the_page_objects() {
    let mut p = page_of("<p id=a>one two</p>");
    drag(&mut p, &[(1.0, 10.0), (100.0, 10.0), (190.0, 10.0)]);
    assert_eq!(say(&mut p, "getSelection() + ''"), "one two");
    let mut p = page_of("<p id=a onselectstart='return false'>one two</p>");
    drag(&mut p, &[(1.0, 10.0), (190.0, 10.0)]);
    assert_eq!(say(&mut p, "getSelection() + ''"), "");
}
#[test]
fn a_slider_follows_the_mouse_and_tells_of_the_end_once() {
    let mut p = page_of("<input id=r type=range value=0 oninput=say(event) onchange=say(event)>");
    drag(&mut p, &[(10.0, 10.0), (100.0, 10.0), (199.0, 10.0)]);
    assert_eq!(say(&mut p, "r.value"), "100");
    let told = say(&mut p, "said.join()");
    assert!(told.starts_with("input,"), "{told}");
    assert_eq!(told.matches("change").count(), 1, "{told}");
}
#[test]
fn a_thing_is_carried_to_where_it_is_wanted() {
    let mut p = page_of(
        "<div id=a draggable=true ondragstart=\"event.dataTransfer.setData('text', 'x')\">a</div>\
         <div id=b ondragover='event.preventDefault()' \
         ondrop=\"said.push('drop ' + event.dataTransfer.getData('text'))\">b</div>\
         <script>a.ondragend = say; a.onclick = say</script>",
    );
    drag(&mut p, &[(20.0, 10.0), (30.0, 25.0), (30.0, 30.0)]);
    assert_eq!(say(&mut p, "said.join()"), "drop x,dragend");
}
#[test]
fn what_is_dropped_where_nobody_wants_it_goes_nowhere() {
    let mut p = page_of(
        "<div id=a draggable=true>a</div><div id=b ondrop=say(event)>b</div>\
         <script>a.ondragend = say</script>",
    );
    drag(&mut p, &[(20.0, 10.0), (30.0, 25.0), (30.0, 30.0)]);
    assert_eq!(say(&mut p, "said.join()"), "dragend");
}
#[test]
fn text_in_a_field_is_marked_and_not_carried_off() {
    let mut p = page_of(
        "<div draggable=true ondragstart=say(event)><input value='one two'></div>\
         <select draggable=true ondragstart=say(event)><option>x</select>",
    );
    drag(&mut p, &[(5.0, 10.0), (60.0, 10.0)]);
    drag(&mut p, &[(5.0, 30.0), (60.0, 60.0)]);
    assert_eq!(say(&mut p, "said.join()"), "");
}
#[test]
fn a_press_belongs_to_what_is_left_when_the_page_takes_away_what_was_pressed() {
    let mut p = page_of(
        "<div id=a onpointerup=say(event) onmouseup=say(event)>\
         <p onpointerdown='this.remove()'>x</p></div>",
    );
    drag(&mut p, &[(20.0, 10.0)]);
    assert_eq!(say(&mut p, "said.join()"), "pointerup,mouseup");
}
#[test]
fn the_times_of_what_a_reader_does_are_counted_and_kept() {
    let mut p = page_of(
        "<p id=a onclick='const t = performance.now(); while (performance.now() < t + 30);'>x</p>\
         <script>var seen = []; new PerformanceObserver(l => seen.push(...l.getEntries())) \
         .observe({ type: 'event', durationThreshold: 16 })</script>",
    );
    drag(&mut p, &[(20.0, 10.0)]);
    p.run(Duration::from_millis(100));
    assert_eq!(say(&mut p, "performance.eventCounts.get('click')"), "1");
    assert_eq!(say(&mut p, "performance.interactionCount"), "1");
    let one = "const c = seen.find(e => e.name == 'click'); \
         [c.duration >= 16, c.target == a, c.interactionId > 0, \
          c.processingEnd - c.processingStart >= 29].join()";
    assert_eq!(say(&mut p, one), "true,true,true,true");
}
#[test]
fn the_click_that_a_label_hands_on_is_counted_but_nothing_that_a_reader_did() {
    let mut p = page_of(
        "<label id=a for=b onclick='slow()'>x</label><input id=b type=checkbox onclick='slow()'>\
         <script>var seen = [], counts = performance.eventCounts.entries(); \
         const slow = () => { const t = performance.now(); while (performance.now() < t + 30); }; \
         new PerformanceObserver(l => seen.push(...l.getEntries())) \
         .observe({ type: 'event', durationThreshold: 16 })</script>",
    );
    drag(&mut p, &[(5.0, 10.0)]);
    p.run(Duration::from_millis(100));
    let all = "seen.filter(e => e.name == 'click').map(e => e.target.id + (e.interactionId > 0)) \
         .sort().join() + [...counts].find(c => c[0] == 'click')[1]";
    assert_eq!(say(&mut p, all), "atrue,bfalse2");
}
#[test]
fn a_page_can_look_up_when_it_was_covered_and_when_it_came_back() {
    let mut p = page_of("<p>x</p>");
    crate::ui::set_hidden(&mut p.vm, true).unwrap();
    crate::ui::set_hidden(&mut p.vm, false).unwrap();
    let all = "const l = performance.getEntriesByType('visibility-state'); \
         [...l.map(e => e.name), l[0].startTime, l[1] instanceof VisibilityStateEntry].join()";
    assert_eq!(say(&mut p, all), "visible,hidden,visible,0,true");
}

#[test]
fn a_press_in_an_editable_text_puts_the_caret_there() {
    let mut p = page_of(
        "<div contenteditable>one <b>two</b></div><div contenteditable id=e><b id=b></b></div>",
    );
    drag(&mut p, &[(199.0, 10.0)]);
    let at = "const s = getSelection(); [s.anchorNode.data, s.anchorOffset].join()";
    assert_eq!(say(&mut p, at), "two,3");
    drag(&mut p, &[(5.0, 30.0)]);
    say(&mut p, "document.execCommand('insertText', false, 'x')");
    assert_eq!(say(&mut p, "e.innerHTML"), "<b id=\"b\">x</b>");
}
#[test]
fn an_empty_text_that_can_be_written_in_is_one_line_tall() {
    let mut p = page_of(
        "<style>div { height: auto }</style><div contenteditable id=a></div>\
         <div id=b></div><div contenteditable id=c style='height: 5px'></div>",
    );
    let tall = "[a, b, c].map(e => e.offsetHeight).join()";
    assert_eq!(say(&mut p, tall), "20,0,5");
}
#[test]
fn a_drawing_tells_which_of_its_shapes_is_at_a_place() {
    let mut p = page_of(
        "<svg id=s width=100 height=100 style='display:block'>\
         <rect id=r x=10 y=10 width=30 height=30 /><circle id=c cx=70 cy=70 r=20 />\
         <path id=n d='M0 90h9v9z' fill=none /></svg>",
    );
    let hits = "[[20, 20], [70, 70], [52, 52], [5, 95]] \
         .map(at => document.elementFromPoint(...at).id).join()";
    assert_eq!(say(&mut p, hits), "r,c,s,s");
}
#[test]
fn nothing_under_the_shade_of_a_dialog_or_out_of_use_is_hit() {
    let mut p = page_of(
        "<p id=a inert>x</p><p id=b>y</p>\
         <dialog id=d style='top: 100px; margin: 0; height: 40px'>z</dialog>",
    );
    let hits = "[[5, 10], [5, 30]].map(at => document.elementFromPoint(...at).id).join()";
    assert_eq!(say(&mut p, hits), ",b");
    say(&mut p, "d.showModal()");
    p.run(Duration::from_millis(50));
    assert_eq!(say(&mut p, hits), "d,d");
}
/// Turns the wheel over a place. True when the page may scroll.
fn turn(p: &mut LivePage, at: At) -> bool {
    p.act(|vm| {
        let n = crate::geometry::hit(vm, None, at).expect("something is there");
        ui::wheel(vm, n, at, (0.0, 10.0))
    })
    .expect("the wheel is heard")
}
#[test]
fn the_wheel_stays_with_what_it_began_to_turn_over() {
    let mut p = page_of(
        "<p id=a>x</p><p id=b>y</p><script>const at = []; \
         onwheel = e => { at.push(e.target.id); if (e.target == a) a.before(b) }</script>",
    );
    assert!(turn(&mut p, (5.0, 10.0)));
    turn(&mut p, (5.0, 10.0));
    assert_eq!(say(&mut p, "at.join()"), "a,a");
    std::thread::sleep(Duration::from_millis(520));
    turn(&mut p, (5.0, 10.0));
    assert_eq!(say(&mut p, "at.join()"), "a,a,b");
}
#[test]
fn the_wheel_and_the_mouse_reach_into_a_frame() {
    let mut p = page_of(
        "<iframe id=f srcdoc='<body style=\"margin:0\"><p id=in style=\"margin:0;height:50px\">x' style='border:0'></iframe>",
    );
    p.run(Duration::from_millis(200));
    say(
        &mut p,
        "for (const k of ['wheel', 'click']) f.contentWindow.addEventListener(k, \
         e => said.push(k + ' ' + e.target.id + ' ' + e.clientX))",
    );
    turn(&mut p, (5.0, 20.0));
    drag(&mut p, &[(5.0, 20.0)]);
    assert_eq!(say(&mut p, "said.join()"), "wheel in 5,click in 5");
}
#[test]
fn the_wheel_moves_what_is_around_a_box_at_its_end_unless_that_keeps_it_there() {
    let rest = |style: &str| {
        let mut p = page_of(&format!(
            "<style>#out {{ height: 100px; overflow: auto }}
             #in {{ height: 50px; overflow: auto; {style} }} p {{ margin: 0; height: 400px }}</style>
             <div id=out><div id=in><p id=a></p></div><p></p></div><script>
             document.getElementById('in').scrollTop = 1000</script>"
        ));
        p.act(|vm| {
            let n = crate::geometry::hit(vm, None, (5.0, 10.0)).expect("a box");
            crate::boxes::scroll::by_wheel(vm, n, (0.0, 30.0));
            Ok(())
        });
        say(&mut p, "document.getElementById('out').scrollTop")
    };
    assert_eq!(rest(""), "30");
    assert_eq!(rest("overscroll-behavior: contain"), "0");
    assert_eq!(rest("overscroll-behavior-x: none"), "30");
}
#[test]
fn a_wheel_moves_a_box_as_it_turns_and_the_box_comes_to_rest_when_it_stands_still() {
    let mut p = page_of(
        "<style>#s { height: 100px; overflow: auto; scroll-snap-type: y mandatory }
         p { margin: 0; height: 100px; scroll-snap-align: start }</style>
         <div id=s><p>1</p><p>2</p><p>3</p><p>4</p><p>5</p></div>",
    );
    let mut turns = |by: f64, times: usize| {
        for _ in 0..times {
            p.act(|vm| {
                let n = crate::geometry::hit(vm, None, (5.0, 10.0)).expect("a box");
                crate::boxes::scroll::by_wheel(vm, n, (0.0, by));
                Ok(())
            });
            // Pages change while they are scrolled.
            say(&mut p, "s.lastChild.textContent += '.', s.scrollHeight");
        }
        let on_the_way = say(&mut p, "s.scrollTop");
        p.run(Duration::from_millis(250));
        (on_the_way, say(&mut p, "s.scrollTop"))
    };
    let seen = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(turns(30.0, 7), seen("210", "200"));
    // A little is enough to go on to the next.
    assert_eq!(turns(10.0, 2), seen("220", "300"));
    assert_eq!(turns(-10.0, 2), seen("280", "200"));
    assert_eq!(turns(-30.0, 9), seen("0", "0"));
}
#[test]
fn the_click_of_a_label_says_what_made_it() {
    let mut p = page_of(
        "<label style='display:block'>text<input type=checkbox id=c style='display:none'>\
         </label><script>c.onclick = e => said.push(e.pointerType, e.clientX)</script>",
    );
    drag(&mut p, &[(5.0, 10.0)]);
    assert_eq!(say(&mut p, "said.join() + c.checked"), "mouse,5true");
}
#[test]
fn what_was_under_the_mouse_is_entered_again_when_it_was_moved() {
    let mut p = page_of(
        "<div id=a><p id=b>x</p></div><script>for (const k of ['over', 'out']) \
         b['onpointer' + k] = say; b.onpointerdown = () => a.append(b)</script>",
    );
    drag(&mut p, &[(5.0, 10.0)]);
    assert_eq!(say(&mut p, "said.join()"), "pointerover,pointerover");
}
#[test]
fn a_carried_thing_keeps_a_list_of_what_it_holds() {
    let mut p = page_of("");
    let script = "const d = new DataTransfer, i = d.items, f = d.files; \
         const one = i.add('x', 'text/plain'); i.add(new File(['y'], 'n')); \
         const all = [one.kind, i.length, f.length, d.types + '', d.files === f]; \
         i.clear(); all.concat(i.length, f.length).join()";
    assert_eq!(say(&mut p, script), "string,2,1,text/plain,Files,true,0,0");
}
#[test]
fn a_box_is_made_larger_by_its_corner_where_its_style_says_so() {
    let mut p = page_of(
        "<style>#a { width: 100px; height: 100px; padding: 5px; overflow: auto }</style>
         <div id=a style='resize: both'></div>",
    );
    drag(&mut p, &[(108.0, 108.0), (128.0, 158.0)]);
    assert_eq!(say(&mut p, "a.style.width + a.style.height"), "120px150px");
    say(&mut p, "a.style = 'resize: inline'");
    drag(&mut p, &[(108.0, 108.0), (128.0, 158.0)]);
    assert_eq!(say(&mut p, "a.style.width + a.style.height"), "120px");
    // Neither from its middle, nor where nothing is said.
    say(&mut p, "a.style = 'resize: both'");
    drag(&mut p, &[(50.0, 50.0), (128.0, 158.0)]);
    say(&mut p, "a.style.resize = ''");
    drag(&mut p, &[(108.0, 108.0), (128.0, 158.0)]);
    assert_eq!(say(&mut p, "a.style.width + a.style.height"), "");
}
#[test]
fn a_part_of_a_drawing_that_is_used_again_hears_of_the_mouse_there() {
    let mut p = page_of(
        "<style>body{margin:0}</style><svg width=300 height=100 style='display:block'><defs>
         <g id=g><rect id=r width=50 height=50 onclick='said.push(event.target.id)' /></g></defs>
         <use id=u href='#g' x=100 onclick='said.push(event.target.id)' /></svg>
         <script>g.addEventListener('click', e => said.push(e.currentTarget.id))</script>",
    );
    drag(&mut p, &[(120.0, 20.0)]);
    assert_eq!(say(&mut p, "said.join()"), "r,g,u");
    say(&mut p, "u.dispatchEvent(new MouseEvent('click'))");
    assert_eq!(say(&mut p, "said.join()"), "r,g,u,u");
}
#[test]
fn a_click_on_a_use_keeps_the_instance_path_inside_the_drawing_part() {
    let mut p = page_of(
        "<style>body{margin:0}</style><svg id=s width=300 height=100 style='display:block'>
         <defs><g id=g><rect id=r width=50 height=50 /></g></defs>
         <use id=u href='#g' x=100 /></svg>
         <script>
         function hear(e) {
             const ids = e.composedPath().filter(n => n.id).map(n => n.id).join('');
             said.push(e.currentTarget.id + ':' + ids);
         }
         for (const n of [r, g, u, s]) n.addEventListener('click', hear);
         s.addEventListener('click', hear, true);
         </script>",
    );
    drag(&mut p, &[(120.0, 20.0)]);
    assert_eq!(say(&mut p, "said.join()"), "s:us,r:rgus,g:rgus,u:us,s:us");
    say(
        &mut p,
        "said.length = 0; u.dispatchEvent(new MouseEvent('click', {bubbles:true}))",
    );
    assert_eq!(say(&mut p, "said.join()"), "s:us,u:us,s:us");
}

#[test]
fn what_is_typed_in_a_field_is_marked_by_drawing_over_it() {
    let mut p = page_of("<input id=i value='iiiiiiiiii'>");
    drag(&mut p, &[(3.0, 10.0), (100.0, 10.0), (190.0, 10.0)]);
    let marked = "[i.selectionStart < 3, i.selectionEnd, document.activeElement == i].join()";
    assert_eq!(say(&mut p, marked), "true,10,true");
    // A press beside what is marked lets go of it.
    say(&mut p, "i.setSelectionRange(5, 10)");
    drag(&mut p, &[(2.0, 10.0)]);
    let ends = "[i.selectionStart, i.selectionEnd].join()";
    let now = say(&mut p, ends);
    assert!(matches!(&*now, "0,0" | "1,1"), "{now}");
}
#[test]
fn marked_text_is_carried_from_a_field_to_another() {
    let mut p = page_of(
        "<input id=a value='one two' ondragstart=say(event)><input id=b>\
         <script>a.select()</script>",
    );
    drag(&mut p, &[(5.0, 10.0), (20.0, 25.0), (20.0, 30.0)]);
    assert_eq!(
        say(&mut p, "[said.join(), a.value, b.value].join('|')"),
        "dragstart||one two"
    );
}
#[test]
fn marked_text_of_the_page_is_carried_as_text_and_as_html() {
    let mut p = page_of(
        "<p id=a ondragstart=\"said.push(event.target.nodeType)\">one <b>two</b></p>\
         <p id=b ondragover='event.preventDefault()' ondrop=\"said.push(\
         event.dataTransfer.getData('text/plain'), \
         event.dataTransfer.getData('text/html').includes('<b>two</b>'))\">x</p>\
         <script>getSelection().selectAllChildren(a)</script>",
    );
    drag(&mut p, &[(5.0, 10.0), (20.0, 25.0), (20.0, 30.0)]);
    assert_eq!(say(&mut p, "said.join()"), "3,one two,true");
    assert_eq!(
        say(&mut p, "a.textContent"),
        "one two",
        "it was only copied"
    );
}
#[test]
fn a_press_on_marked_text_that_goes_nowhere_puts_the_caret_there() {
    let mut p = page_of("<p id=a>one two</p><script>getSelection().selectAllChildren(a)</script>");
    drag(&mut p, &[(2.0, 10.0)]);
    let now = "const s = getSelection(); [s.isCollapsed, s.anchorNode == a.firstChild].join()";
    assert_eq!(say(&mut p, now), "true,true");
}
#[test]
fn what_was_agreed_on_is_told_at_the_end_though_nobody_canceled_the_drop() {
    let mut p = page_of(
        "<div id=a draggable=true ondragstart=\"event.dataTransfer.effectAllowed = 'link'\" \
         ondragend=\"said.push(event.dataTransfer.dropEffect)\">a</div>\
         <div ondragover=\"event.preventDefault(); event.dataTransfer.dropEffect = 'link'\">b</div>",
    );
    drag(&mut p, &[(20.0, 10.0), (30.0, 25.0), (30.0, 30.0)]);
    assert_eq!(say(&mut p, "said.join()"), "link");
}
#[test]
fn a_thing_is_carried_into_a_frame_which_counts_from_its_own_corner() {
    let mut p = page_of(
        "<div id=a draggable=true ondragstart=\"event.dataTransfer.setData('text', 'x')\" \
         ondragend=\"said.push('end ' + event.clientY)\">a</div>\
         <iframe id=f srcdoc='<body style=\"margin:0\"><p id=in style=\"margin:0;height:50px\">x' \
         style='border:0;display:block'></iframe>",
    );
    p.run(Duration::from_millis(200));
    say(
        &mut p,
        "const w = f.contentWindow; w.addEventListener('dragover', e => e.preventDefault()); \
         w.addEventListener('drop', e => said.push(e.target.id, e.clientX, e.clientY, \
         e.dataTransfer instanceof w.DataTransfer))",
    );
    drag(&mut p, &[(20.0, 10.0), (30.0, 40.0), (30.0, 45.0)]);
    assert_eq!(say(&mut p, "said.join()"), "in,30,25,true,end 45");
}
#[test]
fn what_is_under_the_mouse_after_a_press_is_carried_and_not_what_was_moved_away() {
    let mut p = page_of(
        "<div id=a draggable=true ondragstart='said.push(event.target.id)'>\
         <p id=b>x</p></div><div id=c></div>\
         <script>a.onmousedown = () => c.append(b)</script>",
    );
    drag(&mut p, &[(20.0, 10.0), (30.0, 60.0)]);
    assert_eq!(say(&mut p, "said.join()"), "a");
}
#[test]
fn the_list_of_types_is_the_same_until_something_changes() {
    let mut p = page_of("");
    let script = "const d = new DataTransfer; d.setData('text/plain', 'x'); const had = d.types; \
         d.clearData('text/uri-list'); const same = d.types === had; d.clearData(); \
         [same, d.types === had].join()";
    assert_eq!(say(&mut p, script), "true,false");
}
#[test]
fn a_page_in_xml_has_the_handlers_that_its_attributes_say() {
    let options = Options {
        book: Some(Rc::new(kobo_paint::FontBook::new())),
        ..Options::default()
    };
    let net = Box::new(crate::net::Offline::new());
    let mut p = LivePage::new("https://example.org/", options, net);
    p.set_type("application/xhtml+xml");
    p.read(
        "<html xmlns='http://www.w3.org/1999/xhtml'><body>\
         <p id='a' onclick='this.title = event.type'>x</p></body></html>",
    );
    p.end();
    p.run(Duration::from_millis(50));
    let script = "const a = document.getElementById('a'); a.click(); a.title";
    assert_eq!(say(&mut p, script), "click");
}
#[test]
fn an_old_page_reads_from_a_mouse_event_what_was_left_and_what_was_entered() {
    let mut p = page_of(
        "<div id=a>a</div><div id=b>b</div><script>for (const k of ['mouseout', 'mouseover', \
         'pointerover']) addEventListener(k, e => said.push([k, (e.fromElement || '').id, \
         (e.toElement || '').id].join(' ')))</script>",
    );
    drag(&mut p, &[(5.0, 10.0)]);
    say(&mut p, "said.length = 0");
    drag(&mut p, &[(5.0, 30.0)]);
    let want = "pointerover  ,mouseout a b,mouseover a b";
    assert_eq!(say(&mut p, "said.join()"), want);
}
#[test]
fn every_move_is_told_at_once_to_whoever_asks_for_that() {
    let mut p = page_of(
        "<div id=a>a</div><script>for (const k of ['rawupdate', 'move', 'down', 'up']) \
         a.addEventListener('pointer' + k, say); a.onpointerrawupdate = e => \
         said.push(e.bubbles, e.cancelable, e.getCoalescedEvents().length)</script>",
    );
    drag(&mut p, &[(5.0, 10.0)]);
    assert_eq!(
        say(&mut p, "said.join()"),
        "pointerrawupdate,true,false,1,pointermove,pointerdown,pointerup"
    );
}
const FRAMED: &str = "<div id=a>a</div><iframe id=f srcdoc='<html id=all><body \
     style=\"margin:0\"><p id=in style=\"margin:0;height:50px\">x' \
     style='border:0;display:block'></iframe>";
/// Writes down in both windows what is told of a pointer, and of whom.
const BOTH: &str =
    "const w = f.contentWindow; for (const [t, win] of [['out', window], ['in', w]]) \
     for (const k of ['over', 'out', 'enter', 'leave', 'up', 'down']) win.addEventListener( \
     'pointer' + k, e => said.push([t, k, e.target.id, e.relatedTarget && e.relatedTarget.id] \
     .join(' ')))";
#[test]
fn a_page_is_told_that_the_pointer_went_into_a_frame_but_not_to_what_is_in_it() {
    let mut p = page_of(FRAMED);
    p.run(Duration::from_millis(200));
    drag(&mut p, &[(5.0, 10.0)]);
    say(&mut p, BOTH);
    drag(&mut p, &[(5.0, 30.0)]);
    let told = say(&mut p, "said.join()");
    assert!(
        told.starts_with("out out a f,out over f a,in over in "),
        "{told}"
    );
}
#[test]
fn a_mouse_that_was_pressed_in_a_frame_stays_with_it_until_it_is_let_go_of() {
    let mut p = page_of(FRAMED);
    p.run(Duration::from_millis(200));
    say(&mut p, BOTH);
    drag(&mut p, &[(5.0, 30.0), (5.0, 10.0)]);
    assert_eq!(
        say(&mut p, "said.filter(s => / up /.test(s)).join()"),
        "in up all "
    );
}
#[test]
fn only_the_document_that_was_pressed_gets_a_pointer_to_itself() {
    let mut p = page_of(FRAMED);
    p.run(Duration::from_millis(200));
    say(
        &mut p,
        "f.contentWindow.onpointerdown = e => a.setPointerCapture(e.pointerId); \
         a.ongotpointercapture = say",
    );
    drag(&mut p, &[(5.0, 30.0), (5.0, 35.0)]);
    assert_eq!(say(&mut p, "said.length"), "0");
}
#[test]
fn a_page_hears_first_that_the_pointer_was_taken_away_and_then_that_it_left() {
    let mut p = page_of(
        "<div id=a>a</div><script>for (const k of ['down', 'cancel', 'out', 'leave']) \
         a.addEventListener('pointer' + k, say); a.onlostpointercapture = say; \
         a.onpointercancel = e => said.push(e.clientX)</script>",
    );
    p.act(|vm| {
        let id = ui::new_pointer(vm, PointerKind::Touch);
        let under = crate::geometry::hit(vm, None, (5.0, 10.0));
        ui::pointer_move(vm, id, under, (5.0, 10.0))?;
        ui::pointer_down(vm, id, 0)?;
        ui::pointer_cancel(vm, id)
    });
    assert_eq!(
        say(&mut p, "said.join()"),
        "pointerdown,pointercancel,0,lostpointercapture,pointerout,pointerleave"
    );
}
#[test]
fn a_link_in_text_that_is_written_leads_nowhere_when_it_is_pressed() {
    let mut p = page_of("<div contenteditable><a href='javascript:said.push(1)'>link</a></div>");
    drag(&mut p, &[(5.0, 10.0)]);
    assert_eq!(say(&mut p, "said.length"), "0");
}

#[test]
fn two_presses_are_no_double_click_when_something_was_typed_between_them() {
    let mut p = page_of("<input id=a><script>a.addEventListener('dblclick', say)</script>");
    let types = |p: &mut LivePage, text: &str| {
        for c in text.chars() {
            let key = crate::typing::Key::letter(c);
            p.act(|vm| crate::typing::press(vm, &key, false).map(|_| ()))
                .expect("the key is heard");
        }
    };
    drag(&mut p, &[(150.0, 10.0)]);
    types(&mut p, "one");
    drag(&mut p, &[(150.0, 10.0)]);
    types(&mut p, "two");
    assert_eq!(say(&mut p, "a.value + said"), "onetwo");
    // With nothing between them they are one.
    drag(&mut p, &[(150.0, 10.0)]);
    drag(&mut p, &[(150.0, 10.0)]);
    assert_eq!(say(&mut p, "'' + said"), "dblclick");
}
