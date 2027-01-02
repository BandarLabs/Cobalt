//! Whether a reader really sees an element: nothing lies over it, and nothing
//! changes how it looks. Whoever sells a place on a page wants to know that no
//! other part of it was put over the place, or the place shown so faintly that
//! nobody could have seen what they agreed to.
//!
//! All boxes of a page have to be looked at for that. Few pages ask, and those
//! that do have to wait a tenth of a second between two answers.

use crate::css::{cascade, props};
use crate::focus::flat_ancestors;
use crate::geometry::{ask, box_of};
use crate::page::{page, Page};
use crate::rect::Rect;
use crate::scene::{read, skin};
use kobo_dom::{ns, NodeId};
use kobo_js::shape::QuickMap;
use kobo_js::Vm;
use std::sync::LazyLock;

/// What makes an element look other than it says, with the word for nothing.
static LOOKS: LazyLock<[(u16, &str); 5]> = LazyLock::new(|| {
    [
        ("opacity", "1"),
        ("filter", "none"),
        ("backdrop-filter", "none"),
        ("mix-blend-mode", "normal"),
        ("mask-image", "none"),
    ]
    .map(|(name, usual)| (props::id(name), usual))
});
/// What draws beside a box.
static BEYOND: LazyLock<[u16; 5]> = LazyLock::new(|| {
    [
        "box-shadow",
        "text-shadow",
        "filter",
        "column-rule-style",
        "row-rule-style",
    ]
    .map(props::id)
});

/// Whether all of an area of an element is seen as the element draws it.
/// `area` is told in what is in view of its document.
pub fn is_uncovered(vm: &mut Vm, n: NodeId, area: Rect) -> bool {
    let (mut n, mut area) = (n, area);
    // No page has frames in one another as deep as this.
    for _ in 0..100 {
        if is_altered(vm, n) || is_covered(vm, n, &area) {
            return false;
        }
        let p = page(vm);
        let Some(f) = crate::frame::around(p, p.dom.node(n).doc) else {
            return true;
        };
        let Some((way, [w, h])) = ask(vm, |b, p| b.content_way(p, f)).flatten() else {
            return false;
        };
        let Some(left) = area.shared(&Rect::new(0.0, 0.0, w, h)) else {
            return false;
        };
        (n, area) = (f, way.rect([left.x, left.y, left.width, left.height]));
    }
    false
}
/// Whether an element, or one around it, is seen through, colored in another
/// way, turned or made smaller.
fn is_altered(vm: &mut Vm, n: NodeId) -> bool {
    if &*cascade::named(vm, (n, 0), "visibility") != "visible" {
        return true;
    }
    // One whose anchor is out of sight is not drawn at all.
    if ask(vm, |b, p| b.is_in_veiled(p, n)).unwrap_or_default() {
        return true;
    }
    let way = ask(vm, |b, p| b.pieces(p, n)).flatten();
    let is_plain = |all: &[crate::boxes::quads::Piece]| all.iter().all(|p| p.way().is_plain());
    if way.is_some_and(|all| !is_plain(&all)) {
        return true;
    }
    let named = LOOKS.iter().filter(|l| cascade::was_named(&[l.0]));
    let named: Vec<_> = named.collect();
    if named.is_empty() {
        return false;
    }
    let p = page(vm);
    let all: Vec<NodeId> = flat_ancestors(p, n)
        .filter(|&a| p.dom.is_element(a))
        .collect();
    all.into_iter().any(|a| {
        let own = cascade::names(vm, (a, 0));
        let mut all = named.iter().filter(|l| own.has(l.0));
        all.any(|l| &*cascade::value(vm, (a, 0), l.0) != l.1)
    })
}
/// Whether something else is drawn over an area of an element.
fn is_covered(vm: &mut Vm, n: NodeId, area: &Rect) -> bool {
    let doc = page(vm).dom.node(n).doc;
    let beyond = beyond(vm, doc, area);
    let all = ask(vm, |b, p| b.over(p, doc, area, &beyond)).unwrap_or_default();
    // Parts of a drawing have no boxes, and the drawing stands for them.
    let own = page(vm);
    let has_box = |a: &NodeId| all.contains(a);
    let Some(n) = flat_ancestors(own, n).find(has_box) else {
        return false;
    };
    for o in all {
        if o == n {
            return false;
        }
        let p = page(vm);
        let is_related =
            flat_ancestors(p, o).any(|a| a == n) || flat_ancestors(p, n).any(|a| a == o);
        if !is_related && !is_gone(vm, o) {
            return true;
        }
    }
    false
}
/// Whether an element cannot be seen at all, so that it hides nothing.
fn is_gone(vm: &mut Vm, n: NodeId) -> bool {
    let opacity = LOOKS[0].0;
    if !cascade::was_named(&[opacity]) {
        return false;
    }
    let p = page(vm);
    let all: Vec<NodeId> = flat_ancestors(p, n)
        .filter(|&a| p.dom.is_element(a))
        .collect();
    all.into_iter().any(|a| {
        let has = cascade::names(vm, (a, 0)).has(opacity);
        has && &*cascade::value(vm, (a, 0), opacity) == "0"
    })
}
/// Where the elements of a document draw something beside their boxes. That of
/// a part of a drawing belongs to the drawing.
fn beyond(vm: &mut Vm, doc: NodeId, area: &Rect) -> QuickMap<NodeId, Vec<Rect>> {
    let mut out: QuickMap<NodeId, Vec<Rect>> = QuickMap::default();
    let [of_box, of_text, filter, columns, rows] = *BEYOND;
    if !cascade::was_named(&*BEYOND) {
        return out;
    }
    let dom = &page(vm).dom;
    let all: Vec<NodeId> = dom
        .descendants(doc)
        .filter(|&n| dom.is_element(n))
        .collect();
    for n in all {
        let k = (n, 0);
        let own = cascade::names(vm, k);
        let mut casts: Vec<Cast> = Vec::new();
        for p in [of_box, of_text] {
            if own.has(p) {
                let t = cascade::value(vm, k, p);
                casts.extend(read::shadows(&t).iter().filter_map(Cast::of));
            }
        }
        if own.has(filter) {
            let t = cascade::value(vm, k, filter);
            casts.extend(skin::cast(&t).map(|(offset, soft)| Cast { offset, more: soft }));
        }
        if own.has(columns) || own.has(rows) {
            if let Some(r) = covering_line(vm, n, area) {
                out.entry(n).or_default().push(r);
            }
        }
        if casts.is_empty() {
            continue;
        }
        let Some(r) = box_of(vm, n) else { continue };
        let all = casts.iter().map(|c| c.from(&r));
        let holder = drawing_of(page(vm), n);
        out.entry(holder).or_default().extend(all);
    }
    out
}
/// Keep only the first piece that actually overlaps the observed area.
fn covering_line(vm: &mut Vm, n: NodeId, area: &Rect) -> Option<Rect> {
    let gaps = ask(vm, |b, p| b.visible_gaps(p, n, area))??;
    let rules = crate::scene::gaps::Rules::read(vm, (n, 0), gaps.columns);
    let letters = read::color(&cascade::named(vm, (n, 0), "color"))
        .unwrap_or(kobo_paint::scene::Color([0, 0, 0, 255]));
    let mut covered = None;
    for (parts, by) in gaps.pieces {
        rules.each(&parts, letters, by, |r, _, _, color| {
            if color.0[3] == 0 || covered.is_some() {
                return;
            }
            let [x, y] = r.at;
            let [w, h] = r.size;
            let r = gaps.way.rect([x, y, w, h].map(f64::from));
            covered = gaps
                .area
                .shared(&r)
                .filter(|r| r.width > 0.05 && r.height > 0.05);
        });
        if covered.is_some() {
            break;
        }
    }
    covered
}
/// A shadow: where it lies from what throws it, and how much further it goes.
struct Cast {
    offset: [f32; 2],
    more: f32,
}
impl Cast {
    fn of(s: &read::Shadow) -> Option<Cast> {
        (!s.inset && s.color.0[3] > 0).then_some(Cast {
            offset: s.offset,
            more: s.blur + s.spread,
        })
    }
    fn from(&self, r: &Rect) -> Rect {
        let [x, y] = self.offset.map(f64::from);
        r.moved(x, y).grown([f64::from(self.more); 4])
    }
}
/// The outermost drawing that an element is a part of, or itself.
fn drawing_of(p: &Page, n: NodeId) -> NodeId {
    let is_svg = |a: &NodeId| p.dom.element(*a).is_some_and(|e| e.name.ns == ns!(svg));
    let all = flat_ancestors(p, n).take_while(is_svg);
    all.last().unwrap_or(n)
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use std::rc::Rc;
    use std::time::Duration;

    /// What an observer says of `#a` before and after a script.
    fn seen(html: &str, change: &str) -> String {
        let options = Options {
            fonts: Some(Rc::new(kobo_flow::Average)),
            frame: Duration::from_millis(1),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://example.com/", options, net);
        p.read(&format!(
            "<!doctype html><style>body {{ margin: 0 }} div {{ width: 100px; height: 100px }}
            </style>{html}<script>
            const all = [];
            new IntersectionObserver(es => es.forEach(e => all.push(e.isVisible)),
                {{ trackVisibility: true, delay: 100 }}).observe(a);
            </script>"
        ));
        p.end();
        p.run(Duration::from_millis(300));
        p.eval(change).expect("it runs");
        p.run(Duration::from_millis(300));
        p.eval("all.join()").expect("it answers")
    }
    #[test]
    fn an_element_is_seen_until_another_one_lies_over_a_part_of_it() {
        let html = "<div id=a></div><div id=b>x</div>";
        assert_eq!(seen(html, "b.style.marginTop = '-10px'"), "true,false");
        assert_eq!(
            seen(html, "b.style.boxShadow = '0 -20px 0 0 red'"),
            "true,false"
        );
        assert_eq!(
            seen(html, "b.style.cssText = 'margin-top:-10px;opacity:0'"),
            "true"
        );
    }
    #[test]
    fn lines_between_items_can_cover_another_box_beyond_the_edge() {
        let html = "<style>
          #a { position:absolute; top:120px }
          #b { position:absolute; display:flex; flex-direction:column;
               z-index:1; height:20px; row-gap:20px; row-rule:40px solid black }
          #b i { flex:none; width:0; height:120px }
          </style><div id=a></div><div id=b><i></i><i></i></div>";
        assert_eq!(seen(html, "b.style.overflow = 'hidden'"), "false,true");
        assert_eq!(
            seen(html, "b.style.rowRuleColor = 'transparent'"),
            "false,true"
        );
        assert_eq!(seen(html, "b.style.left = '120px'"), "false,true");
    }
    #[test]
    fn a_gap_line_above_a_flex_box_can_cover_what_is_before_it() {
        let html = "<style>
          #b { position:absolute; top:180px; display:flex; flex-direction:column;
               z-index:1; height:20px; row-gap:200px; row-rule:20px solid black }
          #b i { flex:none; width:0; height:10px }
          #b i:first-child { margin-bottom:-210px }
          </style><div id=a></div><div id=b><i></i><i></i></div>";
        assert_eq!(seen(html, "b.style.rowRuleStyle = 'none'"), "false,true");
    }
    #[test]
    fn what_is_in_an_element_or_under_it_does_not_cover_it() {
        let html = "<div id=c style='position:absolute;z-index:-1'></div>
            <div id=a><div id=b style='position:relative'>x</div></div>";
        assert_eq!(seen(html, "c.style.zIndex = 1"), "true,false");
    }
    #[test]
    fn an_element_that_is_seen_through_or_turned_is_not_seen_as_it_is() {
        let html = "<div id=b><div id=a></div></div>";
        assert_eq!(seen(html, "b.style.opacity = 0.99"), "true,false");
        assert_eq!(
            seen(html, "b.style.transform = 'skew(30deg)'"),
            "true,false"
        );
        assert_eq!(seen(html, "b.style.transform = 'translate(5px)'"), "true");
    }
}
