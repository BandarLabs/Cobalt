//! Image maps: which `area` of a picture is at a place in view.
//!
//! An area has no box of its own, so nothing here costs a page anything before
//! somebody asks what is under a finger or a pointer.

use crate::css::cascade;
use crate::number;
use crate::page::page;
use kobo_dom::{local_name, Dom, LocalName, NodeId, Text};
use kobo_js::Vm;

/// So many areas of a map are looked at, and so many numbers of each.
const MOST: usize = 10_000;

/// Whether an element is an image that names a map.
pub fn has_map(dom: &Dom, n: NodeId) -> bool {
    dom.is_html(n, &local_name!("img")) && dom.has_attr(n, &local_name!("usemap"))
}
/// The map that an image names, by its name or its id.
fn map_of(dom: &Dom, img: NodeId) -> Option<NodeId> {
    let given = dom.attr(img, &local_name!("usemap"))?.to_str();
    let name = given.split_once('#')?.1;
    if name.is_empty() {
        return None;
    }
    let name = Text::from(name);
    let map = LocalName::from("map");
    let names = [local_name!("name"), local_name!("id")];
    let is_it =
        |n: &NodeId| dom.is_html(*n, &map) && names.iter().any(|a| dom.attr(*n, a) == Some(&name));
    dom.descendants(dom.root(img)).find(is_it)
}
/// The topmost area of an image at a place in view.
pub fn area_at(vm: &mut Vm, img: NodeId, at: (f64, f64)) -> Option<NodeId> {
    let dom = &page(vm).dom;
    if !has_map(dom, img) {
        return None;
    }
    let map = map_of(dom, img)?;
    let area = local_name!("area");
    let all = dom.descendants(map).filter(|&n| dom.is_html(n, &area));
    let all: Vec<NodeId> = all.take(MOST).collect();
    if all.is_empty() {
        return None;
    }
    let spot = crate::geometry::ask(vm, |b, p| b.spot(p, img, at)).flatten()?;
    let zoom = cascade::zoom(vm, (img, 0));
    let zoom = if zoom > 0.0 { zoom } else { 1.0 };
    let from = |side: usize| spot.border[side] + spot.padding[side];
    let own = [(spot.at.0 - from(3)) / zoom, (spot.at.1 - from(0)) / zoom];
    let dom = &page(vm).dom;
    all.into_iter().find(|&a| covers(dom, a, own))
}
fn covers(dom: &Dom, area: NodeId, [x, y]: [f64; 2]) -> bool {
    let attr = |name: &str| dom.attr(area, &LocalName::from(name)).map(Text::to_str);
    let shape = attr("shape").unwrap_or_default().to_ascii_lowercase();
    let at = numbers(&attr("coords").unwrap_or_default());
    match (&*shape, &at[..]) {
        ("default", _) => true,
        ("circle" | "circ", &[cx, cy, r, ..]) => r > 0.0 && (x - cx).hypot(y - cy) <= r,
        ("poly" | "polygon", corners) if corners.len() >= 6 => is_within(corners, x, y),
        ("circle" | "circ" | "poly" | "polygon", _) => false,
        (_, &[a, b, c, d, ..]) => {
            (a.min(c)..a.max(c)).contains(&x) && (b.min(d)..b.max(d)).contains(&y)
        }
        _ => false,
    }
}
/// Whether a place is within the corners of an area, of which every second
/// layer is a hole.
fn is_within(corners: &[f64], x: f64, y: f64) -> bool {
    let all: Vec<[f64; 2]> = corners.chunks_exact(2).map(|c| [c[0], c[1]]).collect();
    let next = all.iter().cycle().skip(1);
    let crossed = all.iter().zip(next).filter(|([ax, ay], [bx, by])| {
        (*ay > y) != (*by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax
    });
    crossed.count() % 2 == 1
}
/// The rules for a list of numbers, which take nearly anything: what stands
/// before a number is passed over, and what stands behind it as well.
fn numbers(s: &str) -> Vec<f64> {
    let is_gap = |c: char| matches!(c, ' ' | '\t' | '\n' | '\x0C' | '\r' | ',' | ';');
    let begins = |c: char| c.is_ascii_digit() || matches!(c, '.' | '-');
    let mut out = Vec::new();
    let mut rest = s.trim_start_matches(is_gap);
    while !rest.is_empty() && out.len() < MOST {
        rest = rest.trim_start_matches(|c| !is_gap(c) && !begins(c));
        let end = rest.find(is_gap).unwrap_or(rest.len());
        let (one, more) = rest.split_at(end);
        out.push(number::real(&Text::from(one)).unwrap_or(0.0));
        rest = more.trim_start_matches(is_gap);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::{LivePage, Options};
    use std::rc::Rc;

    #[test]
    fn the_numbers_of_an_area_are_found_among_anything() {
        for (s, want) in [
            ("2,2,10,10", &[2.0, 2.0, 10.0, 10.0][..]),
            (",,2;,;2,;,10 \t\r\n10;;", &[2.0, 2.0, 10.0, 10.0]),
            ("2a2b20c20,2,10,10", &[2.0, 2.0, 10.0, 10.0]),
            ("='2,2,10,10' ", &[2.0, 2.0, 10.0, 10.0]),
            (".4,-4,1e1%", &[0.4, -4.0, 10.0]),
            ("2\u{2000}2", &[2.0]),
            ("a", &[0.0]),
            ("", &[]),
        ] {
            assert_eq!(numbers(s), want, "{s}");
        }
    }

    #[test]
    fn a_place_on_an_image_belongs_to_the_area_of_its_map_that_is_there() {
        let options = Options {
            fonts: Some(Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", options, net);
        p.read(
            "<!DOCTYPE html><style>body { margin: 0 } img { display: block; width: 300px;
             height: 300px }</style><img id=img usemap=#x style='padding: 10px 0 0 20px'>
             <img id=other usemap=#X><map name=x><area id=a coords='10,10,2,2'>
             <area id=c shape=circ coords='50,50,10'><area id=p shape=POLY
             coords='100,100,200,100,100,200,150,50,200,200,9'></map>",
        );
        p.end();
        let at = |x: i32, y: i32| format!("document.elementFromPoint({x}, {y}).id");
        for (x, y, id) in [
            (25, 15, "a"),
            (21, 15, "img"),
            (70, 69, "c"),
            (62, 52, "img"),
            (121, 111, "p"),
            (170, 135, "img"),
            (5, 315, "other"),
        ] {
            assert_eq!(p.eval(&at(x, y)).as_deref(), Ok(id), "{x} {y}");
        }
        p.eval("document.querySelector('map').name = ''").unwrap();
        assert_eq!(p.eval(&at(25, 15)).as_deref(), Ok("img"));
        p.eval("document.querySelector('map').id = 'x'").unwrap();
        assert_eq!(p.eval(&at(25, 15)).as_deref(), Ok("a"));
    }

    #[test]
    fn a_place_in_a_picture_belongs_to_the_area_that_its_map_has_there() {
        let options = Options {
            fonts: Some(Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://example.com/", options, net);
        p.read(
            "<!doctype html><style>body{margin:0}</style>
            <img id=i usemap=#m style='display:block;width:200px;height:100px'>
            <map name=m><area id=a coords=0,0,50,50 href=/a>
            <area id=b shape=circle coords='100 50 20' href=/b>
            <area id=c shape=poly coords='150,0,200,0,200,50' href=/c></map>",
        );
        p.end();
        let ask = "[[10, 10], [100, 60], [195, 10], [155, 40], [60, 90]]
            .map(([x, y]) => document.elementFromPoint(x, y).id).join()";
        assert_eq!(p.eval(ask).as_deref(), Ok("a,b,c,i,i"));
    }
}
