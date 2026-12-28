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
fn a_field_fills_its_cell_of_a_grid_and_a_tick_does_not() {
    let html = "<div style='display:grid;width:300px'><input id=i style='box-sizing:border-box'>
        <input id=t type=checkbox></div>";
    assert_eq!(
        told(html, "i.offsetWidth + ' ' + (t.offsetWidth < 30)"),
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
