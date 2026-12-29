//! Pictures with places in them that lead somewhere: `usemap`, `map` and
//! `area`.

use crate::geometry::ask;
use crate::page::page;
use kobo_dom::{local_name, Dom, NodeId};
use kobo_js::Vm;

/// The area of a picture's map that a place in view is in. The first of them
/// counts where several lie over each other.
pub fn at(vm: &mut Vm, img: NodeId, at: (f64, f64)) -> Option<NodeId> {
    let dom = &page(vm).dom;
    if !dom.is_html(img, &local_name!("img")) {
        return None;
    }
    let map = named(dom, img, &dom.attr(img, &local_name!("usemap"))?.to_str())?;
    let areas = dom.descendants(map);
    let areas: Vec<NodeId> = areas
        .filter(|&n| dom.is_html(n, &local_name!("area")))
        .collect();
    let (way, size) = ask(vm, |b, p| b.content_way(p, img)).flatten()?;
    let (x, y) = way.undo(at)?;
    let by = crate::geometry::zoom_of(vm, img);
    let dom = &page(vm).dom;
    let at = (x / by, y / by);
    let size = size.map(|s| s / by);
    areas.into_iter().find(|&n| holds(dom, n, size, at))
}
/// The map that `#name` stands for in the tree of a picture.
fn named(dom: &Dom, img: NodeId, says: &str) -> Option<NodeId> {
    let name = says.split_once('#')?.1;
    if name.is_empty() {
        return None;
    }
    let mut all = dom.descendants(dom.root(img));
    all.find(|&n| {
        let is = |a| dom.attr(n, a).is_some_and(|t| t.to_str() == name);
        dom.is_html(n, &local_name!("map")) && (is(&local_name!("name")) || is(&local_name!("id")))
    })
}
fn holds(dom: &Dom, area: NodeId, [w, h]: [f64; 2], (x, y): (f64, f64)) -> bool {
    if !(0.0..w).contains(&x) || !(0.0..h).contains(&y) {
        return false;
    }
    let shape = dom.attr(area, &local_name!("shape")).map(|t| t.to_str());
    let shape = shape.unwrap_or_default().to_ascii_lowercase();
    let coords = dom.attr(area, &local_name!("coords")).map(|t| t.to_str());
    let c = numbers(&coords.unwrap_or_default());
    match &*shape {
        "default" => true,
        "circle" | "circ" => {
            let [cx, cy, r, ..] = c[..] else { return false };
            r > 0.0 && (x - cx).hypot(y - cy) <= r
        }
        "poly" | "polygon" => c.len() >= 6 && is_within(&c, x, y),
        _ => {
            let [a, b, c, d, ..] = c[..] else {
                return false;
            };
            (a.min(c)..=a.max(c)).contains(&x) && (b.min(d)..=b.max(d)).contains(&y)
        }
    }
}
/// The numbers of a list with anything between them that is none.
fn numbers(t: &str) -> Vec<f64> {
    let is_between = |c: char| c.is_ascii_whitespace() || matches!(c, ',' | ';');
    let all = t.split(is_between).filter(|w| !w.is_empty());
    all.map(|w| {
        w.parse()
            .ok()
            .filter(|n: &f64| n.is_finite())
            .unwrap_or(0.0)
    })
    .collect()
}
/// Whether a place is in what a line goes around an odd number of times.
fn is_within(line: &[f64], x: f64, y: f64) -> bool {
    let all: Vec<(f64, f64)> = line.chunks_exact(2).map(|p| (p[0], p[1])).collect();
    let next = all.iter().cycle().skip(1);
    let crossed = all
        .iter()
        .zip(next)
        .filter(|(a, b)| (a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0);
    crossed.count() % 2 == 1
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use std::rc::Rc;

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
