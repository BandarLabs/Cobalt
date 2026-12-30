//! Which letter of the page is at a place in view, for pages that say what a
//! word means when it is touched, or let a reader write beside it.

use crate::conv;
use crate::geometry::{ask, topmost};
use crate::idl::{illegal_this, new_object, op, ro, Interface, Method, INTERFACE};
use crate::layout;
use crate::page::{page, wrap};
use crate::rect::Rect;
use kobo_dom::NodeId;
use kobo_js::{Call, Res, Value, Vm};

/// So many nodes below the element at the place are looked through.
const LOOKED_AT: usize = 5000;

struct Caret(NodeId, u32);
crate::idl::plain_data!(Caret);

pub static CARET_POSITION: Interface = Interface {
    name: "CaretPosition",
    attrs: &[ro("offsetNode", get).with(0), ro("offset", get).with(1)],
    methods: &[op("getClientRect", 0, |vm, c| {
        let Some(&Caret(n, at)) = vm.host_data::<Caret>(c.this) else {
            return illegal_this(vm);
        };
        Ok(match bar(vm, n, at) {
            Some(r) => crate::rect::object(vm, r),
            None => Value::NULL,
        })
    })],
    ..INTERFACE
};
fn get(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(&Caret(n, at)) = vm.host_data::<Caret>(c.this) else {
        return illegal_this(vm);
    };
    Ok(match c.data {
        0 => wrap(vm, n),
        _ => Value::num(f64::from(at)),
    })
}
/// The place before a letter, which is as wide as nothing.
fn bar(vm: &mut Vm, n: NodeId, at: u32) -> Option<Rect> {
    layout::refresh_for_script(vm);
    if !page(vm).dom.is_text(n) {
        let r = ask(vm, |b, p| b.border(p, n))??;
        return Some(Rect::new(r.x, r.y, 0.0, r.height));
    }
    let before = ask(vm, |b, p| b.text_rects(p, n, 0, at))?;
    if let Some(r) = before.last() {
        return Some(Rect::new(r.x + r.width, r.y, 0.0, r.height));
    }
    let r = *ask(vm, |b, p| b.text_rects(p, n, at, at + 1))?.first()?;
    Some(Rect::new(r.x, r.y, 0.0, r.height))
}

/// For documents.
pub const METHODS: &[Method] = &[
    op("caretPositionFromPoint", 2, |vm, c| {
        crate::idl::need(vm, c, 2)?;
        let Some((n, at)) = find(vm, c)? else {
            return Ok(Value::NULL);
        };
        let o = new_object(vm, &CARET_POSITION, Caret(n, at));
        page(vm).hold(o, move |v| v.push(n));
        Ok(o.into())
    }),
    op("caretRangeFromPoint", 0, |vm, c| {
        let found = find(vm, c)?;
        Ok(found.map_or(Value::NULL, |p| crate::range::new_range(vm, p, p).into()))
    })
    .with(1),
];

fn find(vm: &mut Vm, c: &Call) -> Res<Option<(NodeId, u32)>> {
    let mut place = [0.0; 2];
    for (i, p) in place.iter_mut().enumerate() {
        let v = c.arg(vm, i);
        // Only one of the two methods may be asked without a place.
        if !v.is_undefined() || c.data == 0 {
            *p = conv::double(vm, v)?;
        }
    }
    let at = (place[0], place[1]);
    let top = topmost(vm, c, at)?;
    Ok(top.map(|top| nearest(vm, top, at)))
}
/// The place in the text of the page that is nearest to a place in view, for
/// whoever marks text by dragging.
pub fn at(vm: &mut Vm, at: (f64, f64)) -> Option<(NodeId, u32)> {
    let doc = page(vm).doc();
    let top = *crate::geometry::under(vm, doc, at).first()?;
    Some(nearest(vm, top, at))
}
/// The same for something that must be known: nothing where the page has no
/// layout of its own.
pub fn letter(vm: &mut Vm, place: (f64, f64)) -> Option<(NodeId, u32)> {
    crate::layout::own(page(vm))?;
    let doc = page(vm).doc();
    let top = *crate::geometry::under(vm, doc, place).first()?;
    // Beside the text of an element that shows a tree of its own, that text is
    // what a person means.
    let dom = &page(vm).dom;
    if dom.element(top).is_some_and(|e| e.shadow.is_some()) {
        let mut texts = Vec::new();
        let mut open = vec![top];
        for _ in 0..LOOKED_AT {
            let Some(n) = open.pop() else { break };
            if dom.is_text(n) {
                texts.push(n);
            }
            open.extend(crate::boxes::flat_kids(dom, n).into_iter().rev());
        }
        return Some(among(vm, texts, place).unwrap_or_else(|| nearest(vm, top, place)));
    }
    Some(nearest(vm, top, place))
}
fn nearest(vm: &mut Vm, top: NodeId, (x, y): (f64, f64)) -> (NodeId, u32) {
    let dom = &page(vm).dom;
    // What is within these is not the page's to see, or no text at all.
    let is_closed = ["input", "textarea", "select", "audio", "video"]
        .iter()
        .any(|&t| dom.is_html(top, &t.into()));
    if is_closed || dom.element(top).is_some_and(|e| e.shadow.is_some()) {
        let parent = dom.node(top).parent;
        return parent.map_or((top, 0), |p| (p, dom.index_of(top)));
    }
    if let Some(found) = crate::svg::letter_at(vm, top, (x, y)) {
        return found;
    }
    let dom = &page(vm).dom;
    let texts: Vec<NodeId> = dom
        .descendants(top)
        .take(LOOKED_AT)
        .filter(|&n| dom.is_text(n))
        .collect();
    among(vm, texts, (x, y)).unwrap_or((top, 0))
}
/// The place in some texts that is nearest.
fn among(vm: &mut Vm, texts: Vec<NodeId>, (x, y): (f64, f64)) -> Option<(NodeId, u32)> {
    let found = ask(vm, |b, p| {
        // The nearest line, those at the same height first.
        let off = |from: f64, to: f64, at: f64| (from - at).max(at - to).max(0.0);
        // Of the spaces between two elements nothing is to be seen.
        let mut best: Option<((f64, f64, bool), NodeId, Rect)> = None;
        for n in texts {
            for r in b.text_rects(p, n, 0, u32::MAX) {
                let across = off(r.x, r.x + r.width, x);
                let far = (off(r.y, r.y + r.height, y), across, r.width == 0.0);
                if best.as_ref().is_none_or(|b| far < b.0) {
                    best = Some((far, n, r));
                }
            }
        }
        let (_, n, line) = best?;
        // How much of that line the text takes when it ends before a letter.
        let from_right = std::cell::Cell::new(false);
        let reach = |to: u32| -> f64 {
            let all = b.text_rects(p, n, 0, to);
            let Some(r) = all.last().filter(|r| r.y + r.height > line.y + 0.5) else {
                return -1.0;
            };
            if r.y > line.y + line.height - 0.5 {
                return f64::INFINITY;
            }
            // The whole line says nothing about where it begins.
            if r.width < line.width - 0.5 {
                from_right.set((r.x - line.x).abs() > 0.5);
            }
            r.width
        };
        let goal = || match from_right.get() {
            true => line.x + line.width - x,
            false => x - line.x,
        };
        let (mut low, mut high) = (0, p.dom.length(n));
        reach(high.min(1));
        while low < high {
            let middle = low + (high - low) / 2;
            let taken = reach(middle);
            match taken < goal() {
                true => low = middle + 1,
                false => high = middle,
            }
        }
        // Whichever side of the letter is nearer.
        let (before, after) = (reach(low.saturating_sub(1)), reach(low));
        let goal = goal();
        let is_nearer = low > 0 && (goal - before.max(0.0)).abs() < (after - goal).abs();
        Some((n, if is_nearer { low - 1 } else { low }))
    });
    found.flatten()
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use std::rc::Rc;

    fn page_of(html: &str) -> LivePage {
        let options = Options {
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://example.org/", options, net);
        p.read(html);
        p
    }

    #[test]
    fn a_page_is_told_which_letter_is_at_a_place() {
        let mut p = page_of(
            "<style>body{margin:0;font:16px/20px serif;width:120px}</style>\
             <p id=a style='margin:0'>one two three <b>four five six</b> seven eight</p>\
             <p id=r dir=rtl style='margin:0'>\u{5d0}\u{5d1}\u{5d2}\u{5d3}\u{5d4}</p><input id=i>",
        );
        _ = p.eval(
            "const all = t => { const r = document.createRange(); let bad = 0; \
             for (let i = 0; i < t.length; i++) { r.setStart(t, i); r.setEnd(t, i + 1); \
             const b = r.getBoundingClientRect(); if (b.width < 2) continue; \
             for (const [part, to] of [[0.2, i], [0.8, i + 1]]) { \
               const at = r.startContainer.parentNode.dir == 'rtl' ? 1 - part : part; \
               const c = document.caretPositionFromPoint(b.x + b.width * at, b.y + 9); \
               if (c.offsetNode != t || c.offset != to) bad++; } } return bad }",
        );
        let bad =
            "[a.firstChild, a.childNodes[1].firstChild, a.lastChild, r.firstChild].map(all).join()";
        assert_eq!(p.eval(bad).as_deref(), Ok("0,0,0,0"));
        let other =
            "const c = document.caretPositionFromPoint(5, i.getBoundingClientRect().y + 5); \
             const s = document.caretRangeFromPoint(1, 5); \
             [c.offsetNode == document.body, c.offset, s.collapsed, s.startOffset, \
              document.caretPositionFromPoint(-1, 5), c instanceof CaretPosition].join()";
        assert_eq!(p.eval(other).as_deref(), Ok("true,2,true,0,,true"));
    }

    #[test]
    fn text_is_marked_from_one_place_in_view_to_another() {
        let mut p = page_of(
            "<style>body{margin:0;font:16px/20px serif}</style>\
             <p style='margin:0'>one two</p><p style='margin:0'>three <img> four</p>",
        );
        let ends = p.act(|vm| Ok((super::at(vm, (0.0, 10.0)), super::at(vm, (500.0, 10.0)))));
        let Some((Some(a), Some(b))) = ends else {
            panic!("no text there: {ends:?}")
        };
        assert_eq!((a.1, b.1), (0, 7));
        let boxes = |p: &mut LivePage| p.act(|vm| Ok(crate::geometry::marked(vm))).unwrap();
        assert!(boxes(&mut p).is_empty(), "nothing is marked yet");
        p.act(|vm| {
            crate::selection::mark(vm, a, b);
            Ok(())
        });
        assert_eq!(
            p.eval("getSelection().toString()").as_deref(),
            Ok("one two")
        );
        assert_eq!(boxes(&mut p).len(), 1);
        // Drawn upwards from the end of the second line, over a picture.
        p.act(|vm| {
            let end = super::at(vm, (500.0, 30.0)).unwrap();
            crate::selection::mark(vm, end, a);
            Ok(())
        });
        let all = boxes(&mut p);
        assert_eq!(all.len(), 3, "only text is told of: {all:?}");
        assert!(all.iter().all(|r| r.width > 0.0));
    }

    #[test]
    fn what_is_marked_in_a_field_is_told_of_while_the_field_has_the_focus() {
        let mut p = page_of(
            "<style>body{margin:0}input,textarea{display:block;font:16px/20px serif;width:100px}</style>\
             <input id=i value='one two'><textarea id=t rows=3>a b\nc d</textarea>\
             <input id=long value='mmmmmmmmmmmmmmmmmmmmmmmmmmmmmm'>\
             <input id=day type=date value='2026-12-30'>",
        );
        let boxes = |p: &mut LivePage| {
            p.act(|vm| Ok(crate::geometry::marked_in_field(vm)))
                .unwrap()
        };
        let edges = |p: &mut LivePage, id: &str| -> Vec<f64> {
            let ask = format!(
                "(r => [r.left, r.top, r.right, r.bottom].join())({id}.getBoundingClientRect())"
            );
            let told = p.eval(&ask).unwrap();
            told.split(',').map(|x| x.parse().unwrap()).collect()
        };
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
    }
}
