//! The order in which the keyboard goes through a flexible box or a grid.
//!
//! `reading-flow` has a box gone through as it is seen, or as its styles put it
//! together, and `reading-order` moves single items in that. The order is
//! worked out when a key asks for it, from the places that the layout gave.

use crate::boxes::Boxes;
use crate::css::cascade::named;
use crate::geometry;
use crate::page::{page, Page};
use kobo_dom::NodeId;
use kobo_js::Vm;
use std::collections::HashMap;

/// For each box that has an order of its own, what is right in it. Elements in
/// it that have no box themselves are listed with what is in them, so that this
/// stays together.
pub type Flows = HashMap<NodeId, Vec<NodeId>>;

/// How the items of a box follow each other.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    /// As in the document.
    Source,
    /// As `order` has it.
    Order,
    /// Line by line as it is seen.
    Lines,
    Rows,
    Columns,
    /// One lane after the other.
    Lanes,
}
fn way_of(flow: &str, display: &str) -> Option<Way> {
    let display = display.strip_prefix("inline-").unwrap_or(display);
    let of = |kind: &str, way| (display == kind).then_some(way);
    match flow {
        "source-order" => {
            let known = [
                "block",
                "flow-root",
                "list-item",
                "flex",
                "grid",
                "grid-lanes",
            ];
            known.contains(&display).then_some(Way::Source)
        }
        "flex-flow" => of("flex", Way::Order),
        "flex-visual" => of("flex", Way::Lines),
        "grid-order" => of("grid", Way::Order).or_else(|| of("grid-lanes", Way::Order)),
        "grid-rows" => of("grid", Way::Rows),
        "grid-columns" => of("grid", Way::Columns),
        "grid-lanes-order" => of("grid-lanes", Way::Order),
        "grid-lanes-track" => of("grid-lanes", Way::Lanes),
        _ => None,
    }
}

/// The boxes of the running window that have an order of their own. A page
/// that has none pays for no more than the question.
pub fn flows(vm: &mut Vm) -> Flows {
    let boxes = page(vm).part_ref::<Boxes>();
    if boxes.is_none_or(|b| b.reading.is_empty()) {
        return Flows::default();
    }
    let all = geometry::ask(vm, |b, p| {
        let doc = p.doc();
        let all = b.reading.iter().copied();
        let is_here = |&n: &NodeId| p.dom.node(n).connected && p.dom.node(n).doc == doc;
        all.filter(is_here).collect::<Vec<_>>()
    });
    let mut out = Flows::default();
    for n in all.unwrap_or_default() {
        let flow = named(vm, (n, 0), "reading-flow");
        let display = named(vm, (n, 0), "display");
        if let Some(way) = way_of(&flow, &display) {
            arrange(vm, n, way, &mut out);
        }
    }
    out
}
/// The elements that are right in another as they are shown.
pub(super) fn shown_in(p: &Page, n: NodeId) -> Vec<NodeId> {
    if p.dom.is_slot(n) {
        let taken = p.dom.flattened_nodes(n);
        let taken: Vec<_> = taken.into_iter().filter(|&c| p.dom.is_element(c)).collect();
        if !taken.is_empty() {
            return taken;
        }
    }
    let shadow = p.dom.element(n).and_then(|e| e.shadow);
    p.dom.child_elements(shadow.unwrap_or(n)).collect()
}

struct Item {
    n: NodeId,
    /// The element around it that has no box, by its place in the list.
    within: Option<usize>,
    has_box: bool,
    /// It stands where its own styles put it.
    placed: bool,
    order: i32,
    reading: i32,
}
fn arrange(vm: &mut Vm, holder: NodeId, way: Way, out: &mut Flows) {
    let whole = |t: &str| t.parse::<i32>().unwrap_or(0);
    let mut all: Vec<Item> = Vec::new();
    let mut open: Vec<(NodeId, Option<usize>)> = Vec::new();
    let first = shown_in(page(vm), holder);
    open.extend(first.into_iter().rev().map(|c| (c, None)));
    while let Some((n, within)) = open.pop() {
        let has_box = &*named(vm, (n, 0), "display") != "contents";
        let position = named(vm, (n, 0), "position");
        let item = Item {
            n,
            within,
            has_box,
            placed: has_box && matches!(&*position, "absolute" | "fixed"),
            order: whole(&named(vm, (n, 0), "order")),
            reading: whole(&named(vm, (n, 0), "reading-order")),
        };
        if !has_box {
            // What is put into a slot stands beside what is around that, and
            // any other element keeps what is in it together.
            let is_slot = page(vm).dom.is_slot(n);
            let into = if is_slot { within } else { Some(all.len()) };
            let inside = shown_in(page(vm), n);
            open.extend(inside.into_iter().rev().map(|c| (c, into)));
            if is_slot {
                continue;
            }
        }
        all.push(item);
    }
    let mut turns: Vec<usize> = (0..all.len()).filter(|&i| all[i].has_box).collect();
    if way != Way::Source {
        turns.sort_by_key(|&i| (all[i].placed, if all[i].placed { 0 } else { all[i].order }));
    }
    let flowing = turns.iter().take_while(|&&i| !all[i].placed).count();
    let flowing = if way == Way::Source { 0 } else { flowing };
    let items: Vec<NodeId> = turns[..flowing].iter().map(|&i| all[i].n).collect();
    let seen = match way {
        Way::Source | Way::Order => (0..flowing).collect(),
        Way::Lines => by_line(vm, holder, &items),
        Way::Rows | Way::Columns | Way::Lanes => by_track(vm, holder, &items, way),
    };
    let moved: Vec<usize> = seen.into_iter().map(|i| turns[i]).collect();
    turns[..flowing].copy_from_slice(&moved);
    turns.sort_by_key(|&i| all[i].reading);
    // An element without a box comes where the first thing in it does, and one
    // with nothing in it comes last.
    let empty = (0..all.len()).filter(|&i| !all[i].has_box);
    let mut met = vec![false; all.len()];
    for i in turns.into_iter().chain(empty) {
        let mut at = i;
        while !std::mem::replace(&mut met[at], true) {
            let up = all[at].within;
            let list = up.map_or(holder, |u| all[u].n);
            out.entry(list).or_default().push(all[at].n);
            match up {
                Some(up) => at = up,
                None => break,
            }
        }
    }
    out.entry(holder).or_default();
}
/// The items of a flexible box line by line, as they are seen.
fn by_line(vm: &mut Vm, holder: NodeId, items: &[NodeId]) -> Vec<usize> {
    let direction = named(vm, (holder, 0), "flex-direction");
    let wrap = named(vm, (holder, 0), "flex-wrap");
    let along = usize::from(direction.starts_with("column"));
    let is_back = direction.ends_with("-reverse");
    let mut lines: Vec<Vec<usize>> = vec![Vec::new()];
    if &*wrap == "nowrap" {
        lines[0].extend(0..items.len());
    } else {
        let mut last: Option<[f32; 2]> = None;
        for (i, span) in spans(vm, holder, items).into_iter().enumerate() {
            let span = span.map(|s| s.0[along]);
            // Within a line each one begins after the end of the one before.
            let goes_on = span.zip(last).is_none_or(|(now, before)| match is_back {
                true => now[1] <= before[0] + 0.5,
                false => now[0] + 0.5 >= before[1],
            });
            if !goes_on {
                lines.push(Vec::new());
            }
            if let Some(line) = lines.last_mut() {
                line.push(i);
            }
            last = span.or(last);
        }
    }
    if &*wrap == "wrap-reverse" {
        lines.reverse();
    }
    if is_back {
        lines.iter_mut().for_each(|l| l.reverse());
    }
    lines.concat()
}
type Span = ([[f32; 2]; 2], [usize; 2]);
fn spans(vm: &mut Vm, holder: NodeId, items: &[NodeId]) -> Vec<Option<Span>> {
    let all = geometry::ask(vm, |b, p| {
        let of = |&n: &NodeId| b.item_in(p, n, holder);
        items.iter().map(of).collect()
    });
    all.unwrap_or_else(|| vec![None; items.len()])
}
/// The items of a grid by the tracks that they begin in.
fn by_track(vm: &mut Vm, holder: NodeId, items: &[NodeId], way: Way) -> Vec<usize> {
    let all = spans(vm, holder, items);
    // Lanes are columns, unless only rows were asked for.
    let of_rows = way == Way::Lanes
        && &*named(vm, (holder, 0), "grid-template-columns") == "none"
        && &*named(vm, (holder, 0), "grid-template-rows") != "none";
    let place = |i: usize| -> (usize, f32, usize) {
        let Some((span, [column, row])) = all[i] else {
            return (0, 0.0, 0);
        };
        match way {
            Way::Rows => (row, 0.0, column),
            Way::Lanes if of_rows => (row, span[0][0], 0),
            Way::Lanes => (column, span[1][0], 0),
            _ => (column, 0.0, row),
        }
    };
    let mut out: Vec<usize> = (0..items.len()).collect();
    out.sort_by(|&a, &b| {
        let (a, b) = (place(a), place(b));
        let by_track = a.0.cmp(&b.0);
        by_track.then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2))
    });
    out
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use std::rc::Rc;

    /// The ids of what the Tab key comes to, one after the other.
    fn stops(html: &str) -> String {
        let options = Options {
            width: 500,
            height: 600,
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/page", options, net);
        p.read(html);
        p.end();
        p.scene();
        let mut out = Vec::new();
        while out.len() < 20 && crate::focus::tab(&mut p.vm, false).unwrap_or(false) {
            let (Ok(v) | Err(v)) = p.eval("document.activeElement.id");
            out.push(v);
        }
        out.join(" ")
    }

    #[test]
    fn a_flexible_box_is_gone_through_as_it_is_seen_or_as_it_was_ordered() {
        let of = |style: &str| {
            stops(&format!(
                "<style>a {{ width: 40px; height: 20px }}</style>
                 <div style='width:100px;{style}'><a id=a href=#>a</a><a id=b href=#>b</a>
                 <a id=c href=#>c</a><a id=d href=# style='order:-1'>d</a></div>"
            ))
        };
        assert_eq!(of("display:flex"), "a b c d");
        assert_eq!(of("display:flex;reading-flow:flex-flow"), "d a b c");
        let back = "display:flex;flex-flow:row-reverse;reading-flow:flex-visual";
        assert_eq!(of(back), "c b a d");
        let lines = "display:flex;flex-flow:row-reverse wrap;reading-flow:flex-visual";
        assert_eq!(of(lines), "a d c b");
        // It says nothing of a box of another kind.
        assert_eq!(of("display:flex;reading-flow:grid-rows"), "a b c d");
    }
    #[test]
    fn a_grid_is_gone_through_by_its_rows_or_columns() {
        let of = |flow: &str| {
            stops(&format!(
                "<style>div {{ display: grid; grid-template-areas: 'd b b' 'c c a' }}</style>
                 <div style='reading-flow:{flow}'><a id=a href=# style='grid-area:a'>a</a>
                 <a id=b href=# style='grid-area:b'>b</a><a id=c href=# style='grid-area:c'>c</a>
                 <a id=d href=# style='grid-area:d'>d</a></div>"
            ))
        };
        assert_eq!(of("grid-rows"), "d b c a");
        assert_eq!(of("grid-columns"), "d c b a");
    }
    #[test]
    fn an_item_keeps_what_is_in_it_and_its_place_whatever_its_tabindex_says() {
        let grid = "<div style='display:grid;reading-flow:grid-order'>";
        assert_eq!(
            stops(&format!(
                "{grid}<p id=a tabindex=0 style='order:2'><i id=b tabindex=2>b</i>
                 <i id=c tabindex=1>c</i></p><p id=d tabindex=3 style='order:3'></p>
                 <p id=e tabindex=0 style='order:3;reading-order:-1'></p></div>"
            )),
            "e a c b d"
        );
        // What stands by itself comes last, and an element without a box where
        // the first thing in it does.
        assert_eq!(
            stops(&format!(
                "{grid}<p id=a tabindex=0 style='position:absolute;order:-9'></p>
                 <p id=b tabindex=0 style='order:2'></p><div style='display:contents'>
                 <p id=c tabindex=0 style='order:4'></p><p id=d tabindex=0 style='order:1'></p>
                 </div></div>"
            )),
            "d c b a"
        );
    }
    #[test]
    fn any_block_can_have_its_items_moved_by_reading_order() {
        let of = |display: &str| {
            stops(&format!(
                "<div style='display:{display};reading-flow:source-order'>
                 <a id=a href=# style='reading-order:1'>a</a><a id=b href=#>b</a></div>"
            ))
        };
        assert_eq!(of("block"), "b a");
        assert_eq!(of("inline"), "a b");
    }
}
