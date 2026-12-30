//! Where the text stands that is marked, in the page or in a field.
//!
//! What is typed in a field is no part of the tree, so the marked text of the
//! page does not tell of it.

use kobo_dom::NodeId;
use kobo_js::Vm;
use kobo_page::page::page;
use kobo_page::rect::Rect;
use kobo_page::{field, forms, geometry};

pub fn marked(vm: &mut Vm) -> Vec<Rect> {
    let mut all = geometry::marked(vm);
    all.extend(in_field(vm));
    all
}
/// The ends of what is marked in the field with the focus.
pub fn typed(vm: &mut Vm) -> Option<[(u32, u32); 2]> {
    let (n, from, to) = ends(vm)?;
    Some([(n.raw(), from), (n.raw(), to)])
}
fn ends(vm: &mut Vm) -> Option<(NodeId, u32, u32)> {
    let n = field::focused(page(vm))?;
    let (_, from, to) = field::content(page(vm), n);
    (from < to).then_some((n, from, to))
}
/// A box for each marked line. What is scrolled out of the field is not seen.
fn in_field(vm: &mut Vm) -> Vec<Rect> {
    let Some((n, from, to)) = ends(vm) else {
        return Vec::new();
    };
    let p = page(vm);
    // A date is painted in parts and not as it is written.
    if !field::is_area(p, n) && forms::input_type(&p.dom, n).is_temporal() {
        return Vec::new();
    }
    let text = field::shown(p, n);
    let all = geometry::ask(vm, |b, p| b.typed_rects(p, n, &text, (from, to))).unwrap_or_default();
    let Some(around) = geometry::box_of(vm, n) else {
        return Vec::new();
    };
    all.into_iter().filter_map(|r| both(&r, &around)).collect()
}
/// What two boxes have in common.
fn both(a: &Rect, b: &Rect) -> Option<Rect> {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    let right = (a.x + a.width).min(b.x + b.width);
    let end = (a.y + a.height).min(b.y + b.height);
    (right > x && end > y).then(|| Rect::new(x, y, right - x, end - y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_page::live::{LivePage, Options};
    use std::rc::Rc;

    fn boxes(p: &mut LivePage) -> Vec<Rect> {
        p.act(|vm| Ok(marked(vm))).unwrap()
    }
    /// The left, upper, right and lower edge of an element.
    fn edges(p: &mut LivePage, id: &str) -> Vec<f64> {
        let ask = format!(
            "(r => [r.left, r.top, r.right, r.bottom].join())({id}.getBoundingClientRect())"
        );
        let told = p.eval(&ask).unwrap();
        told.split(',').map(|x| x.parse().unwrap()).collect()
    }

    #[test]
    fn what_is_marked_in_a_field_is_told_of_while_the_field_has_the_focus() {
        let options = Options {
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let net = Box::new(kobo_page::net::Offline::new());
        let mut p = LivePage::new("https://example.org/", options, net);
        p.read(
            "<style>body{margin:0}input,textarea{display:block;font:16px/20px serif;width:100px}</style>\
             <input id=i value='one two'><textarea id=t rows=3>a b\nc d</textarea>\
             <input id=long value='mmmmmmmmmmmmmmmmmmmmmmmmmmmmmm'>\
             <input id=day type=date value='2026-12-30'><p id=text>words</p>",
        );
        assert!(boxes(&mut p).is_empty(), "nothing has the focus yet");
        p.eval("i.focus(); i.setSelectionRange(3, 3)").unwrap();
        assert!(boxes(&mut p).is_empty(), "a place alone is not marked");

        // More letters take more room, and all of it is in the field.
        p.eval("i.setSelectionRange(0, 3)").unwrap();
        let few = boxes(&mut p);
        p.eval("i.select()").unwrap();
        let all = boxes(&mut p);
        assert_eq!((few.len(), all.len()), (1, 1));
        assert!(few[0].width > 0.0 && all[0].width > few[0].width);
        let field = edges(&mut p, "i");
        assert!(all[0].x >= field[0] && all[0].x + all[0].width <= field[2]);
        assert!(all[0].y >= field[1] && all[0].y + all[0].height <= field[3]);

        p.eval("t.focus(); t.select()").unwrap();
        let lines = boxes(&mut p);
        assert_eq!(lines.len(), 2, "one for each line: {lines:?}");
        assert!(lines[1].y > lines[0].y);

        // What does not fit into a field is not marked beside it.
        p.eval("long.focus(); long.select()").unwrap();
        let cut = boxes(&mut p);
        let field = edges(&mut p, "long");
        assert_eq!(cut.len(), 1);
        assert!(cut[0].x >= field[0] && cut[0].x + cut[0].width <= field[2]);

        p.eval("day.focus()").unwrap();
        assert!(boxes(&mut p).is_empty(), "a date is painted in parts");
        p.eval("i.focus(); i.select(); i.blur()").unwrap();
        assert!(boxes(&mut p).is_empty(), "the focus is gone");

        p.eval("getSelection().selectAllChildren(text)").unwrap();
        assert_eq!(boxes(&mut p).len(), 1, "the text of the page as before");
    }
}
