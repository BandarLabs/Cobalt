//! Where boxes stand, as scripts see it.

use crate::net::Offline;
use crate::{LivePage, Options};

/// What a script in a page with these elements comes to.
fn told(html: &str, script: &str) -> String {
    let options = Options {
        fonts: Some(std::rc::Rc::new(kobo_flow::Average)),
        ..Options::default()
    };
    let mut p = LivePage::new("https://a.test/", options, Box::new(Offline::new()));
    p.read(&format!("<!DOCTYPE html><body style=margin:0>{html}"));
    p.end();
    p.eval(script).unwrap()
}

#[test]
fn a_script_is_told_every_track_of_a_grid_in_pixels_with_its_names() {
    let tracks = "['Columns', 'Rows'].map(x => getComputedStyle(g)['gridTemplate' + x]).join(';')";
    let html = "<div id=g style='display:grid;width:100px;
        grid-template-columns:[a] repeat(2, 20px [b]) 1fr'><p style='margin:0;height:10px'></div>";
    assert_eq!(told(html, tracks), "[a] 20px [b] 20px [b] 60px;10px");
    let html = "<div id=g style='display:grid;grid-template-columns:none'></div>";
    assert_eq!(told(html, tracks), "none;none");
}

#[test]
fn a_script_is_told_what_automatic_margins_and_shares_have_come_to() {
    let html = "<div style='width:100px'>
        <div id=d style='width:40px;margin:0 auto;padding-top:10%'></div></div>";
    let ask = "let s = getComputedStyle(d); [s.marginLeft, s.paddingTop].join(' ')";
    assert_eq!(told(html, ask), "30px 10px");
}

#[test]
fn a_cell_puts_its_contents_where_the_newer_of_two_properties_says() {
    let html = "<table cellspacing=0><tr><td id=d style='height:50px;padding:0;align-content:end'>
        <p id=p style='margin:0;height:10px'></table>";
    assert_eq!(told(html, "'' + p.offsetTop"), "40");
}

#[test]
fn a_field_that_takes_a_share_of_a_row_gives_way_to_what_stands_beside_it() {
    let html = "<div style='display:flex;width:300px'><p style='flex:0 0 250px'></p>
        <input id=i style='width:100%;padding:0;margin:0;border:0'></div>";
    assert_eq!(told(html, "'' + i.offsetWidth"), "50");
}

#[test]
fn a_field_fills_its_cell_of_a_grid_and_so_does_a_tick_which_is_no_picture() {
    let html = "<div style='display:grid;width:300px'><input id=i style='box-sizing:border-box'>
        <input id=t type=checkbox></div>";
    assert_eq!(
        told(
            html,
            "i.offsetWidth + ' ' + (t.offsetWidth + 2 * parseFloat(getComputedStyle(t).marginLeft) > 295)"
        ),
        "300 true"
    );
}

#[test]
fn a_row_or_a_column_that_is_put_away_takes_no_room_and_leaves_the_others_as_they_were() {
    let table = |row: &str, column: &str| {
        format!(
            "<style>td{{padding:0}}p{{margin:0;width:20px;height:10px}}</style>
            <table id=t cellspacing=5><col><col style='{column}'>
            <tr><td><p><td><p><tr style='{row}'><td><p><td id=d><p style='width:40px'></table>"
        )
    };
    let ask = "[t.offsetWidth, t.offsetHeight, d.offsetWidth, d.offsetHeight].join(' ')";
    let away = "visibility:collapse";
    assert_eq!(told(&table("", ""), ask), "75 35 40 10");
    assert_eq!(told(&table(away, ""), ask), "75 20 0 0");
    assert_eq!(told(&table("", away), ask), "30 35 0 0");
    let again = "e => { let r = t.rows[1].style; r.visibility = ''; return t.offsetHeight }";
    assert_eq!(told(&table(away, ""), &format!("'' + ({again})()")), "35");
}

#[test]
fn a_sticky_box_that_fits_between_no_edges_stays_at_the_one_where_things_begin() {
    let html = "<div id=s style='height:100px;overflow:hidden;position:relative'>
        <div style='height:200px'></div>
        <div id=d style='position:sticky;top:20px;bottom:0;height:200px'></div>
        <div style='height:200px'></div></div>";
    let ask = "[0, 160, 500].map(y => { s.scrollTop = y; return d.offsetTop }).join(' ')";
    assert_eq!(told(html, ask), "20 180 400");
}

#[test]
fn a_sticky_box_in_another_one_goes_only_as_far_as_that_has_not_taken_it() {
    let html = "<div id=s style='height:100px;overflow:hidden;position:relative'>
        <div style='height:100px'></div>
        <div id=a style='position:sticky;top:10px;height:50px'>
        <div id=b style='position:sticky;top:15px;height:10px'></div></div>
        <div style='height:500px'></div></div>";
    let ask = "s.scrollTop = 200; a.offsetTop + ' ' + b.offsetTop";
    assert_eq!(told(html, ask), "210 5");
}

#[test]
fn what_stands_in_sticky_words_goes_along_with_them_before_it_sticks_itself() {
    let html = "<div id=s style='width:200px;height:200px;overflow:hidden'>
        <div style='height:600px'><div style='height:100px'></div><div style='height:300px'>
        <span id=a style='position:sticky;top:50px'><i id=b
            style='display:block;position:sticky;top:60px;width:100px;height:50px'></i></span>
        </div></div></div>";
    let ask = "let y = e => e.getBoundingClientRect().top - s.getBoundingClientRect().top,
        all = () => y(a) + ' ' + y(b);
        [0, 200, 330].map(to => { s.scrollTop = to; return all() }).join()";
    // Both end where the box around them does.
    assert_eq!(told(html, ask), "100 100,50 60,20 20");
}

#[test]
fn a_margin_that_takes_what_room_is_left_does_not_hold_a_sticky_box() {
    let html = "<div id=s style='width:100px;height:100px;overflow:hidden'>
        <div style='display:flex;flex-direction:column;height:500px'>
        <div id=d style='height:100px;margin-top:auto;position:sticky;bottom:0'></div></div></div>";
    let ask = "'' + (d.getBoundingClientRect().top - s.getBoundingClientRect().top)";
    assert_eq!(told(html, ask), "0");
}

#[test]
fn what_is_moved_or_made_larger_by_a_transform_can_be_scrolled_to_where_it_is_shown() {
    let html = "<div id=s style='width:100px;height:100px;overflow:auto'>
        <div id=d style='width:50px;height:50px;transform:translate(200px,300px)'></div></div>";
    let ask = "let a = s.scrollWidth + ' ' + s.scrollHeight;
        d.style.transform = 'scale(4)'; a + ' ' + s.scrollWidth + ' ' + s.scrollHeight";
    assert_eq!(told(html, ask), "250 350 125 125");
}

#[test]
fn a_box_without_a_size_makes_nothing_to_scroll_to() {
    let html = "<div id=s style='width:100px;height:100px;overflow:auto'>
        <div style='position:relative;left:500px;top:300px;width:0;height:0'></div></div>";
    assert_eq!(
        told(html, "s.scrollWidth + ' ' + s.scrollHeight"),
        "100 100"
    );
}

#[test]
fn what_is_shown_before_the_first_corner_of_a_box_makes_nothing_to_scroll_to() {
    let html = "<div id=s style='width:100px;height:100px;overflow:auto;position:relative'>
        <div style='position:absolute;left:300px;top:-300px;width:50px;height:50px'></div></div>";
    assert_eq!(
        told(html, "s.scrollWidth + ' ' + s.scrollHeight"),
        "100 100"
    );
}

#[test]
fn a_share_of_a_cell_fills_it_and_does_not_go_down_as_well() {
    let html = "<table cellspacing=0><tr><td style='padding:0;height:50px'>
        <div id=d style='height:100%'></div></table>";
    assert_eq!(told(html, "d.offsetTop + ' ' + d.offsetHeight"), "0 50");
}

#[test]
fn a_table_that_is_higher_than_its_rows_gives_that_to_those_nothing_is_said_about() {
    let html = "<style>td{padding:0}</style><table id=t cellspacing=0 style='height:300px'>
        <tr style='height:50px'><td><tr><td><tr style='height:20%'><td></table>";
    let ask = "[...t.rows].map(r => r.offsetHeight).join(' ')";
    assert_eq!(told(html, ask), "50 190 60");
}

#[test]
fn a_cell_that_may_only_be_so_wide_does_not_grow_with_its_words() {
    let html = "<table cellspacing=0 style='width:100px'><tr><td>a
        <td id=d style='max-width:10px;padding:0;overflow:hidden;white-space:nowrap'>many words";
    assert_eq!(told(html, "d.offsetWidth < 60"), "true");
}

#[test]
fn a_form_between_the_rows_of_a_table_is_not_shown() {
    let html = "<table><tr><form id=f><td>a</form></table><form id=g></form>";
    let ask = "[f, g].map(x => getComputedStyle(x).display).join(' ')";
    assert_eq!(told(html, ask), "none block");
}

#[test]
fn a_script_is_told_the_short_form_of_what_is_said_about_columns_and_spaces() {
    let ask = "let s = d.style, out = [];
        for (let [p, v] of [['columns', 'auto 10em'], ['columns', '2 1px / 3px'],
            ['whiteSpace', 'discard-after preserve'], ['whiteSpace', 'collapse nowrap'],
            ['counterReset', 'a b 3'], ['textBox', 'text alphabetic trim-end'],
            ['writingMode', 'tb-rl'], ['content', 'counter(a, none)']]) {
            s.cssText = ''; s[p] = v; out.push(s[p]);
        }
        out.join(';')";
    let said =
        "10em;1px 2 / 3px;preserve discard-after;nowrap;a 0 b 3;trim-end alphabetic;vertical-rl;";
    assert_eq!(told("<div id=d></div>", ask), said);
}

#[test]
fn items_in_lanes_go_where_there_is_room_first() {
    let html = "<style>.l { display: grid-lanes; width: 100px; grid-template-columns: 50px 50px;
         position: relative } .l > * { height: 40px }</style>
         <div class=l><i style='height: 60px'></i><i></i><i id=a></i>
         <i id=b style='grid-column: span 2'></i><i id=c></i></div>
         <div class=l id=d style='grid-auto-flow: dense'><i style='height: 90px'></i><i></i>
         <i style='grid-column: span 2'></i><i id=e></i></div>
         <div class=l id=f style='grid-template: 30px 30px / none; height: 60px'>
         <i style='width: 20px'></i><i style='width: 5px'></i><i id=g></i></div>";
    let at = "[a, b, c, e, g].map(x => x.offsetLeft + ' ' + x.offsetTop).join()";
    assert_eq!(told(html, at), "50 40,0 80,0 120,50 40,20 0");
    let tracks = "[d, f].map(x => getComputedStyle(x).gridTemplateRows).join()";
    assert_eq!(told(html, tracks), "none,30px 30px");
}

#[test]
fn lanes_come_as_often_as_what_is_in_them_has_room() {
    let html = "<div id=a style='display: grid-lanes; width: 300px; gap: 10px;
         grid-template-columns: repeat(auto-fit, max-content)'>
         <i style='width: 90px'></i><i style='width: 40px'></i></div>";
    let tracks = "getComputedStyle(a).gridTemplateColumns";
    assert_eq!(told(html, tracks), "90px 90px 0px");
}

#[test]
fn lanes_are_taken_and_filled_from_their_ends_where_a_page_asks_for_that() {
    let html = |way: &str| {
        format!(
            "<div id=d style='display: grid-lanes; width: 100px; position: relative;
             grid-template-columns: 50px 50px; grid-lanes-direction: {way}'>
             <i style='height: 60px'></i><i style='height: 20px'></i><i style='height: 20px'></i>"
        )
    };
    let at = "[...d.children].map(x => x.offsetLeft + ' ' + x.offsetTop).join()";
    assert_eq!(told(&html("column"), at), "0 0,50 0,50 20");
    assert_eq!(told(&html("column fill-reverse"), at), "0 0,50 40,50 20");
    let both = html("column track-reverse fill-reverse");
    assert_eq!(told(&both, at), "50 0,0 40,0 20");
}

#[test]
fn a_grid_with_a_shape_grows_with_what_is_in_it() {
    let html = "<style>div { display: grid; width: 100px; aspect-ratio: 2 }</style>
         <div id=a><i style='height: 80px'></i></div>
         <div id=b><i style='height: 20px'></i></div>
         <div id=c style='min-height: 0'><i style='height: 80px'></i></div>";
    let ask = "[a, b, c].map(x => x.offsetHeight).join()";
    assert_eq!(told(html, ask), "80,50,50");
}

#[test]
fn shares_of_a_height_nobody_knows_add_nothing_to_a_gap() {
    let html = "<div id=d style='display: grid; row-gap: calc(10% + 5px)'>
         <i style='height: 10px'></i><i style='height: 10px'></i></div>";
    assert_eq!(told(html, "'' + d.offsetHeight"), "25");
}

#[test]
fn a_grid_that_goes_the_other_way_takes_the_tracks_around_it_from_their_end() {
    let html = "<div style='display: grid; width: 100px; position: relative;
         grid-template-columns: 30px 70px'><div id=d style='display: grid; direction: rtl;
         grid-column: span 2; grid-template-columns: subgrid'>
         <i style='height: 10px'></i><i style='height: 10px'></i></div></div>";
    let at = "[...d.children].map(x => x.offsetLeft + ' ' + x.offsetWidth).join()";
    assert_eq!(told(html, at), "30 70,0 30");
}

#[test]
fn columns_that_run_down_the_page_are_the_rows_of_the_grid_around_them() {
    let html = "<div style='display: grid; width: 100px; position: relative;
         grid-template-rows: 30px 70px'><div id=d style='display: grid; grid-row: span 2;
         writing-mode: vertical-lr; grid-template-columns: subgrid'><i></i><i></i></div></div>";
    let at = "[...d.children].map(x => x.offsetTop + ' ' + x.offsetHeight).join()";
    assert_eq!(told(html, at), "0 30,30 70");
}

#[test]
fn rows_that_are_less_than_one_part_together_leave_some_of_the_least_height() {
    let html = "<div id=d style='display: grid; min-height: 200px;
         grid-template-rows: .25fr .25fr'><i></i><i></i></div>";
    let ask = "getComputedStyle(d).gridTemplateRows + ' ' + d.offsetHeight";
    assert_eq!(told(html, ask), "50px 50px 200");
}

#[test]
fn an_item_over_two_lanes_asks_half_of_its_width_of_each() {
    let html = "<div id=d style='display: grid-lanes; width: 300px;
         grid-template-columns: repeat(auto-fill, auto)'>
         <i style='width: 90px; grid-column: span 2'></i></div>";
    let ask = "'' + getComputedStyle(d).gridTemplateColumns.split(' ').length";
    assert_eq!(told(html, ask), "6");
}

#[test]
fn a_grid_that_stands_alone_takes_no_tracks_from_the_one_around_it() {
    let html = "<div style='display: grid; width: 100px; position: relative;
         grid-template-columns: 30px 70px'><div id=d style='display: grid; contain: layout;
         grid-column: span 2; grid-template-columns: subgrid'>
         <i style='height: 10px'></i><i style='height: 10px'></i></div></div>";
    let at = "[...d.children].map(x => x.offsetWidth).join() + ' ' + d.offsetHeight";
    assert_eq!(told(html, at), "100,100 20");
}

#[test]
fn a_box_out_of_the_flow_parts_the_text_around_it_into_two_items() {
    let html = "<div id=a style='display: grid'>a<b style='position: absolute'></b>b</div>
         <div id=b style='display: grid'>ab</div>";
    assert_eq!(told(html, "'' + a.offsetHeight / b.offsetHeight"), "2");
}

#[test]
fn tracks_that_nothing_fills_can_be_scrolled_to() {
    let html = "<div id=d style='display: grid; overflow: hidden; width: 100px; height: 100px;
         padding: 10px; grid-template: 400px / 300px'>
         <i style='width: 10px; height: 10px'></i></div>";
    assert_eq!(
        told(html, "d.scrollWidth + ' ' + d.scrollHeight"),
        "320 420"
    );
}

#[test]
fn attributes_tell_the_shape_of_a_picture_until_it_is_there() {
    let html = "<img id=a width=10 height=20 style='width:50px;height:auto'>
        <input id=b type=image width=.5 height=20><canvas id=c width=2.5 height=1></canvas>";
    let ask = "[a, b, c].map(x => getComputedStyle(x).aspectRatio).join() + a.offsetHeight";
    assert_eq!(told(html, ask), "auto 10 / 20,auto,auto 2 / 1100");
}

#[test]
fn a_list_tells_its_counter_and_a_button_is_never_part_of_a_table() {
    let html = "<ol start=5 id=a><li value=8 id=b></ol><button id=c style='display:table-cell'>
        x</button><i id=d>y</i>";
    let ask = "[getComputedStyle(a).counterReset, getComputedStyle(b).counterSet,
        d.offsetLeft >= c.offsetWidth].join()";
    assert_eq!(told(html, ask), "list-item 4,list-item 8,true");
}

#[test]
fn a_box_in_a_line_stands_there_with_the_line_a_page_chooses() {
    let html = "<div style='font:20px/20px monospace'><i id=a>x</i>
        <div id=b style='display:inline-block;baseline-source:first'>x<br>x<br>x</div></div>";
    assert_eq!(
        told(html, "Math.abs(b.offsetTop - a.offsetTop) < 3"),
        "true"
    );
}

#[test]
fn words_for_a_box_come_to_what_other_boxes_would_have_said() {
    let html = "<style>#a::first-letter, #a::first-line { display: flex }</style>
        <p id=a>x<p id=b style='display:-webkit-box;-webkit-box-orient:vertical;
        -webkit-line-clamp:2'>x<p id=c style='display:math'>x<p id=d style='display:flow'>x";
    let ask = "[[a, '::first-letter'], [a, '::first-line'], [b], [c], [d]]
        .map(x => getComputedStyle(...x).display).join()";
    assert_eq!(told(html, ask), "inline,inline,flow-root,inline,block");
}

#[test]
fn a_page_says_how_strictly_signs_are_kept_off_the_beginning_of_a_line() {
    let html = "<style>div { font: 10px/10px monospace; width: min-content }</style>
        <div id=a>\u{6587}\u{3041}</div><div id=b style='line-break:strict'>\u{6587}\u{3041}</div>
        <div id=c>\u{6587}\u{3005}</div><div id=d style='line-break:loose'>\u{6587}\u{3005}</div>
        <div id=e style='line-break:loose'>\u{6587}\u{30fb}</div>
        <div id=f lang=ja style='line-break:loose'>\u{6587}\u{30fb}</div>";
    let ask = "[a, b, c, d, e, f].map(x => x.offsetHeight / 10).join()";
    assert_eq!(told(html, ask), "2,1,1,2,1,2");
}

#[test]
fn text_beside_a_round_box_follows_its_corners_and_the_room_around_them() {
    let html = "<style>div { float: left; width: 100px; height: 100px; border-radius: 50px }
        body { font: 10px/10px monospace } p { margin: 0; clear: both }</style>
        <p><div style='shape-outside:border-box'></div><i id=a>x</i></p>
        <p><div style='shape-outside:inset(0 0 0 0);shape-margin:10px;margin-right:10px'></div>
        <br><i id=b>x</i></p>";
    let ask = "[a.offsetLeft <= 80 && a.offsetLeft > 70, b.offsetLeft].join()";
    assert_eq!(told(html, ask), "true,110");
}

#[test]
fn text_beside_a_shaped_box_moves_when_nothing_but_its_corners_change() {
    let html = "<style>body { font: 10px/10px monospace }
        #d { float: left; width: 100px; height: 100px; shape-outside: border-box }
        .round { border-radius: 50px }</style><div id=d></div><i id=a>x</i>";
    let ask = "let out = [a.offsetLeft];
        d.className = 'round'; out.push(a.offsetLeft < 90);
        d.className = ''; out.push(a.offsetLeft);
        d.style.borderRadius = '50px'; out.push(a.offsetLeft < 90);
        d.style.borderRadius = '0px'; out.push(a.offsetLeft); out.map(String).join()";
    let all = told(html, ask);
    let all: Vec<&str> = all.split(',').collect();
    assert_eq!([all[1], all[3]], ["true"; 2]);
    assert!(all[0] == all[2] && all[0] == all[4], "{all:?}");
}

#[test]
fn paths_and_shapes_are_told_step_by_step() {
    let ask = "let s = d.style, out = [];
        for (let v of ['path(\"M0,0h5v5z\")', 'path(\"no\")', 'xywh(0 1px 2% 3px)',
            'shape(from center, curve to left top with 1px 2px from origin, hline to right)']) {
            s.clipPath = ''; s.clipPath = v; out.push(getComputedStyle(d).clipPath);
        }
        out.join(';')";
    let said = "path(\"M 0 0 h 5 v 5 Z\");none;inset(1px 98% calc(100% - 4px) 0px);\
        shape(from 50% 50%, curve to 0% 0% with 1px 2px, hline to 100%)";
    assert_eq!(told("<div id=d></div>", ask), said);
}

#[test]
fn a_script_is_told_where_something_is_that_is_left_out() {
    let html = "<div id=a style='width:200px;content-visibility:hidden'>
        <div style='height:10px'></div><div id=b style='width:50%;height:20px'></div></div>
        <p id=c>x</p>";
    let ask = "let high = a.offsetHeight, below = c.offsetTop;
        let r = b.getBoundingClientRect();
        [high, r.width, r.top - a.getBoundingClientRect().top, a.offsetHeight,
         c.offsetTop - below, document.elementFromPoint(r.x + 5, r.y + 5) == b,
         getComputedStyle(b).width, a.innerText].join()";
    assert_eq!(told(html, ask), "0,100,10,0,0,false,100px,");
}

#[test]
fn a_box_keeps_the_size_it_had_when_its_contents_are_left_out() {
    let html = "<style>.off { content-visibility: hidden }</style>
        <div id=a style='contain-intrinsic-height:auto 7px'><p style='height:33px;margin:0'></div>";
    let options = Options {
        fonts: Some(std::rc::Rc::new(kobo_flow::Average)),
        frame: std::time::Duration::ZERO,
        ..Options::default()
    };
    let mut p = LivePage::new("https://a.test/", options, Box::new(Offline::new()));
    p.read(html);
    p.end();
    p.eval("a.offsetHeight; requestAnimationFrame(() => {})")
        .unwrap();
    for _ in 0..50 {
        p.step(std::time::Duration::ZERO);
    }
    let ask = "a.className = 'off'; let first = a.offsetHeight; a.style.containIntrinsicHeight =
        '7px'; first + ' ' + a.offsetHeight";
    assert_eq!(p.eval(ask).unwrap(), "33 7");
}

#[test]
fn a_grid_that_does_not_go_by_its_contents_is_as_large_as_its_tracks() {
    let html = "<div id=a style='display:inline-grid;contain:size;grid:30px auto / 70px auto'>
        <p style='width:500px;height:400px'></div>";
    assert_eq!(told(html, "a.offsetWidth + ' ' + a.offsetHeight"), "70 30");
}

#[test]
fn a_table_in_vertical_writing_has_its_rows_beside_each_other() {
    let html = "<table id=t cellspacing=0 style='writing-mode:vertical-rl;height:100px'>
        <caption style='width:7px'></caption>
        <tr><td id=a style='padding:0;width:20px;height:30px'><td id=b style='padding:0'>
        <tr><td id=c style='padding:0;width:40px'><td></table>";
    let ask = "[t, a, b, c].map(e => { let r = e.getBoundingClientRect();
        return [r.x, r.y, r.width, r.height].map(Math.round) }).join(' ')";
    assert_eq!(
        told(html, ask),
        "0,0,67,100 40,0,20,30 40,30,20,70 0,0,40,30"
    );
}

#[test]
fn a_script_is_told_how_far_something_placed_is_from_the_sides_around_it() {
    let html = "<div style='position:relative;width:200px;height:100px;border:3px solid'>
        <p id=a style='position:absolute;margin:1px;left:10%;width:30px;height:20px'></p>
        <p id=b style='position:relative;margin:0;right:5px;bottom:auto'>x</p>
        <p id=c style='left:10%'></p></div>";
    let ask = "[a, b, c].map(e => { let s = getComputedStyle(e);
        return [s.top, s.right, s.bottom, s.left].join() }).join(' ')";
    let said = "0px,148px,78px,20px 0px,5px,0px,-5px auto,auto,auto,10%";
    assert_eq!(told(html, ask), said);
}

#[test]
fn a_field_lies_along_vertical_lines() {
    let html = "<input type=range id=a><input type=range id=b style='writing-mode:vertical-lr'>";
    let ask = "a.offsetWidth == b.offsetHeight && a.offsetHeight == b.offsetWidth";
    assert_eq!(told(html, ask), "true");
}

#[test]
fn a_column_ends_where_a_page_says_so() {
    let html = "<div style='columns:3;width:300px;column-gap:0;column-fill:auto'>
        <p id=a style='height:10px;margin:0;break-after:column'></p>
        <p id=b style='height:40px;margin:0'></p>
        <p id=c style='height:20px;margin:0;-webkit-column-break-before:always'></p></div>
        <div id=d>x</div>";
    let ask = "[a, b, c].map(e => e.offsetLeft + ' ' + e.offsetTop).join() + d.offsetTop";
    assert_eq!(told(html, ask), "0 0,100 0,200 040");
    // In another column there is only as much room as that has.
    let html = "<div style='columns:2;width:300px;height:50px'><div style='columns:2;
        column-fill:auto'><p style='height:20px;margin:0'></p>
        <p id=a style='height:20px;margin:0'></p></div></div>";
    assert_eq!(told(html, "a.offsetTop"), "0");
}

#[test]
fn shares_of_a_height_reach_further_in_documents_of_old() {
    let html = "<body style='margin:10px'><div><p id=a style='height:50%;margin:0'></div>
        <div style='height:80px'><div><p id=b style='height:25%;margin:0;top:50%'></div></div>
        <table height=100px><td><p id=c style='height:50%;margin:0'></table>";
    let options = Options {
        fonts: Some(std::rc::Rc::new(kobo_flow::Average)),
        ..Options::default()
    };
    let mut p = LivePage::new("https://a.test/", options, Box::new(Offline::new()));
    p.read(html);
    p.end();
    let ask = "[a.offsetHeight * 2 == innerHeight - 20, b.offsetHeight, c.offsetHeight].join()";
    assert_eq!(p.eval(ask).unwrap(), "true,20,47");
}

#[test]
fn the_old_names_of_breaks_tell_pages_from_columns() {
    let html = "<p id=a style='page-break-before: always '>
        <p id=b style='-webkit-column-break-after:always'>
        <p id=c style='page-break-before:column'><p id=d style='page-break-inside:avoid'>";
    let ask = "[a.style.breakBefore, a.style.pageBreakBefore, b.style.breakAfter,
        c.style.breakBefore, d.style.breakInside, getComputedStyle(a).pageBreakBefore].join()";
    assert_eq!(told(html, ask), "page,always,column,,avoid,always");
}

#[test]
fn a_cell_without_a_line_does_not_push_down_those_that_have_one() {
    // Unless a page says so, cells stand in the middle and on no line at all.
    let html = "<style>td{padding:0;vertical-align:baseline}</style><table cellspacing=0><tr>
        <td style='padding:50px 0 30px'></td><td><p id=p style='margin:0'>x</p></td></tr></table>";
    assert_eq!(told(html, "'' + p.offsetTop"), "0");
}

#[test]
fn a_table_without_a_line_stands_on_what_its_cells_have_room_for() {
    let html = "<div style='font-size:0'><i id=a
        style='display:inline-block;width:9px;height:100px'></i><table id=b cellspacing=0
        style='display:inline-table;height:100px'><td style='padding:0;width:9px'></td></table></div>";
    let ask = "'' + (a.getBoundingClientRect().top - b.getBoundingClientRect().top)";
    assert_eq!(told(html, ask), "0");
}

#[test]
fn a_field_that_is_held_on_all_sides_is_as_large_as_that_makes_it() {
    let html = "<div style='position:relative;width:300px;height:100px'><input id=a
        style='position:absolute;inset:10px;box-sizing:border-box;margin:0'><input id=b type=checkbox
        style='position:absolute;inset:10px;margin:0'></div>";
    let ask = "[a, b].map(e => e.offsetWidth + ' ' + e.offsetHeight).join()";
    // A tick is no picture either, and only those keep the size they have.
    assert_eq!(told(html, ask), "280 80,280 80");
}

#[test]
fn a_tick_stands_on_the_line_of_letters_that_lie_on_their_side() {
    let html = |mode: &str| {
        format!(
            "<div style='writing-mode:{mode};text-orientation:sideways'><input type=checkbox id=a
            ><i id=b style='display:inline-block;width:20px;height:9px'></i></div>"
        )
    };
    // What is below such letters is to their left.
    let ask = "'' + (a.getBoundingClientRect().left - b.getBoundingClientRect().left)";
    assert_eq!(told(&html("vertical-lr"), ask), "0");
    assert_eq!(told(&html("vertical-rl"), ask), "0");
}

#[test]
fn the_lines_of_a_page_go_as_those_of_its_body_do() {
    let html = "<style>body{margin:0;direction:rtl}</style><body><i id=a
        style='display:block;width:3000px;height:10px'></i>";
    let ask = "let d = document.documentElement, all = [];
        for (let to of [-100, 100]) { d.scrollLeft = to; all.push(d.scrollLeft) }
        document.body.style.contain = 'layout';
        for (let to of [-100, 100]) { d.scrollLeft = to; all.push(d.scrollLeft) }
        getComputedStyle(d).direction + ' ' + all.join()";
    assert_eq!(told(html, ask), "ltr -100,0,0,0");
}

#[test]
fn a_body_that_is_put_away_does_not_say_how_the_lines_of_a_page_go() {
    let html = "<style>#a{display:inline;direction:rtl}</style><body id=a>x";
    let ask = "let d = document.documentElement, b = document.createElement('body');
        let y = (e, s) => e.getBoundingClientRect()[s];
        let first = y(a, 'right') == y(d, 'right');
        b.style.direction = 'ltr'; b.style.display = 'none'; a.before(b);
        let second = y(a, 'right') == y(d, 'right');
        b.style.display = 'block';
        [first, second, y(a, 'left') == y(d, 'left')].join()";
    assert_eq!(told(html, ask), "true,true,true");
}

#[test]
fn a_field_whose_lines_go_down_is_as_thick_as_one_whose_lines_go_across() {
    let html = "<input id=a><input id=b style='writing-mode:vertical-rl'>";
    assert_eq!(told(html, "'' + (a.offsetHeight == b.offsetWidth)"), "true");
}

#[test]
fn a_cell_goes_by_the_height_that_it_is_told_and_not_by_limits() {
    let html = "<div style='display:table'><div id=a style='display:table-cell;width:9px;
        height:40px;min-height:50px'></div></div>";
    assert_eq!(told(html, "'' + a.offsetHeight"), "40");
}

#[test]
fn a_box_among_items_is_met_first_where_its_order_puts_it_over_the_others() {
    let html = |order: i32| {
        format!(
            "<style>p{{margin:0;width:40px;height:20px}}</style><div style='display:flex'>
            <p id=a style='order:{order}'></p><p id=b style='margin-left:-40px'></p></div>"
        )
    };
    let ask = "document.elementFromPoint(20, 10).id";
    assert_eq!(told(&html(0), ask), "b");
    let ask = "a.style.marginLeft = '-40px'; b.style.marginLeft = 0;
        document.elementFromPoint(20, 10).id";
    assert_eq!(told(&html(1), ask), "a");
}

#[test]
fn a_field_says_how_long_its_text_is_when_that_does_not_fit() {
    let html = "<input id=a style='width:100px;padding:0;border:0'>";
    let ask = "a.value = 'x'.repeat(200); let long = a.scrollWidth > 300;
        a.value = 'x'; long + ' ' + a.scrollWidth";
    assert_eq!(told(html, ask), "true 100");
}

#[test]
fn a_place_is_told_from_the_nearest_box_around_that_is_not_as_enlarged() {
    let html = "<div style='position:relative'><div id=b style='padding-top:7px'>
        <div id=a style='zoom:2;margin-left:3px;height:5px'></div></div></div>";
    let ask = "[a.offsetParent == b, a.offsetLeft, b.offsetParent == b.parentNode].join()";
    assert_eq!(told(html, ask), "true,3,true");
}

#[test]
fn the_margins_of_several_empty_blocks_in_a_box_along_lines_fall_together() {
    let blocks = "<div style='margin-top:20px'></div> <div style='margin-top:100px'></div>";
    let html = format!("<div><span>{blocks} <b id=a>x</b></span></div>");
    let ask = "'' + a.getBoundingClientRect().top";
    let alone = told("<div><b id=a>x</b></div>", ask);
    let below: f64 = told(&html, ask).parse().unwrap();
    assert_eq!(below - alone.parse::<f64>().unwrap(), 100.0);
    // An edge of the box makes a line, and that ends what falls together.
    let html = format!("<div><span style='padding-left:1px'>{blocks} <b id=a>x</b></span></div>");
    assert!(told(&html, ask).parse::<f64>().unwrap() > 100.0);
}

#[test]
fn a_box_with_nothing_but_a_blank_stays_on_the_line_that_ends_with_blanks() {
    let html = |rest: &str| {
        format!(
            "<div style='width:0;font:10px/10px serif'>one <span id=a> </span><b id=b>{rest}</b>\
             </div>"
        )
    };
    let ask = "[a, b].map(e => e.offsetTop).join()";
    let tops = told(&html("two"), ask);
    let tops: Vec<i32> = tops.split(',').map(|t| t.parse().unwrap()).collect();
    assert_eq!(tops[1] - tops[0], 10, "{tops:?}");
}

#[test]
fn a_float_in_lines_that_go_up_stands_where_they_begin() {
    let html = "<div style='writing-mode:sideways-lr;width:50px;height:100px'>
        <div id=a style='float:left;width:10px;height:10px'></div>
        <div id=b style='float:right;width:10px;height:10px'></div></div>";
    let ask = "[a, b].map(e => e.getBoundingClientRect().top).join()";
    assert_eq!(told(html, ask), "90,0");
}

#[test]
fn a_query_about_the_window_measures_by_the_letters_that_a_page_begins_with() {
    let html = "<div id=a style='width:100ch'></div>";
    let ask = "let many = innerWidth * 100 / a.getBoundingClientRect().width;
        '' + matchMedia(`(min-width:${many - 1}ch) and (max-width:${many + 1}ch)`).matches";
    assert_eq!(told(html, ask), "true");
}

#[test]
fn the_edges_of_a_cell_are_shares_of_the_columns_without_the_room_around_them() {
    let html = "<style>table{border-spacing:10px 0}td{padding:0}p{margin:0;width:100px}</style>
        <table><td style='padding-left:50%'><p id=a></p><td><p></table>";
    let ask = "'' + (a.getBoundingClientRect().left - 10)";
    assert_eq!(told(html, ask), "105");
}

#[test]
fn a_table_among_words_stands_on_its_first_row_though_that_is_empty() {
    let html = |rows: &str| {
        format!(
            "<style>table{{display:inline-table;border-spacing:0}}td{{height:16px;width:9px;
            padding:0}}</style><div><table id=a>{rows}</table><i id=b
            style='display:inline-block;height:1px;width:1px'></i></div>"
        )
    };
    let ask = "'' + (b.getBoundingClientRect().bottom - a.getBoundingClientRect().top)";
    assert_eq!(told(&html("<tr><td><tr><td>"), ask), "16");
    assert_eq!(told(&html("<tr><td>"), ask), "16");
}

#[test]
fn a_box_turned_about_its_own_middle_reaches_no_further_in_columns() {
    let html = "<div id=s style='columns:3;width:300px;height:100px;column-gap:0;column-fill:auto;
        overflow:auto'><div id=d style='height:200px'></div></div>";
    let ask = "let all = [s.scrollWidth];
        for (let t of ['rotate(180deg)', 'translateX(100px)', 'translateX(200px)']) {
            d.style.transform = t; all.push(s.scrollWidth) } all.join()";
    assert_eq!(told(html, ask), "300,300,300,400");
}

#[test]
fn an_item_on_the_last_line_of_two_rows_does_not_say_where_the_first_line_is() {
    let html = "<div style='display:flex;align-items:baseline'>
        <div id=a style='display:grid;grid-template:50px 50px/50px'>
            <div style='grid-area:1/1;height:20px;align-self:start'></div>
            <div style='grid-area:1/1/3/2;height:90px;align-self:last baseline'></div></div>
        <div id=b style='width:10px;height:60px'></div></div>";
    assert_eq!(told(html, "a.offsetTop - b.offsetTop"), "40");
}

#[test]
fn a_share_of_a_width_that_is_not_known_goes_by_the_shape_and_what_is_inside() {
    let html = "<style>.f{width:fit-content}.r{width:100%;aspect-ratio:1/2;height:100px}</style>
        <div class=f id=a><div class=r></div></div>
        <div class=f id=b><div class=r><div style='width:80px'></div></div></div>";
    assert_eq!(told(html, "a.offsetWidth + ' ' + b.offsetWidth"), "50 80");
}

#[test]
fn offset_reads_follow_layout_and_ignore_transforms() {
    let html = "<div style='position:relative;border:3px solid'>
        <div id=d style='width:20.499px;height:8px;transform:scale(2);margin-left:7px'></div>
        <div style='width:80px;line-height:12px'><span id=s>A<br>B</span></div></div>";
    let ask = "const read=()=>{
            const lines=s.getClientRects();
            const spans=lines.length===2 &&
                s.offsetHeight === Math.round(lines[1].bottom-lines[0].top);
            return [d.offsetWidth,d.offsetHeight,d.offsetLeft,spans].join(',');
        };
        const before=read();
        d.style.width='33px'; d.style.height='11px';
        const after=read();
        d.style.display='none'; [before,after,read()].join('|')";
    let parts = told(html, ask);
    assert_eq!(parts, "21,8,7,true|33,11,7,true|0,0,0,true");
}
