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
