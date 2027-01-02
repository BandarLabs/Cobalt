//! Tables: their rows, sections and cells.

use crate::conv;
use crate::error::dom_error;
use crate::global::this_is;
use crate::html::{CAPTION, CELL, ROW, SECTION, TABLE};
use crate::idl::{illegal_this, need, op, ro, rw, same, Interface};
use crate::lists::{collection, Query};
use crate::page::{page, wrap, wrap_or_null, Page};
use crate::reflect::is_a;
use kobo_dom::{local_name, ns, Dom, NodeId};
use kobo_js::atom::Atom;
use kobo_js::{Call, Res, Value, Vm};
use std::rc::Rc;

fn is_row(dom: &Dom, n: NodeId) -> bool {
    dom.is_html(n, &local_name!("tr"))
}
fn is_cell(dom: &Dom, n: NodeId) -> bool {
    dom.is_html(n, &local_name!("td")) || dom.is_html(n, &local_name!("th"))
}
/// The parts of a table, as its members are numbered: caption, head, foot, body.
const PARTS: [&str; 4] = ["caption", "thead", "tfoot", "tbody"];
fn is_part(dom: &Dom, n: NodeId, i: usize) -> bool {
    dom.element(n)
        .is_some_and(|e| e.name.ns == ns!(html) && &*e.name.local == PARTS[i])
}
fn is_section(dom: &Dom, n: NodeId) -> bool {
    (1..4).any(|i| is_part(dom, n, i))
}
fn part(dom: &Dom, table: NodeId, i: usize) -> Option<NodeId> {
    dom.child_elements(table).find(|&c| is_part(dom, c, i))
}
/// The rows in the order they are shown: those of heads, then those of bodies
/// and of the table itself, then those of feet.
fn rows_of(p: &Page, table: NodeId) -> Vec<NodeId> {
    let dom = &p.dom;
    let mut head = Vec::new();
    let mut body = Vec::new();
    let mut foot = Vec::new();
    for c in dom.child_elements(table) {
        let rows = dom.child_elements(c).filter(|&r| is_row(dom, r));
        if is_row(dom, c) {
            body.push(c);
        } else if is_part(dom, c, 1) {
            head.extend(rows);
        } else if is_part(dom, c, 2) {
            foot.extend(rows);
        } else if is_part(dom, c, 3) {
            body.extend(rows);
        }
    }
    head.extend(body);
    head.extend(foot);
    head
}
fn children_like(p: &Page, n: NodeId, like: fn(&Dom, NodeId) -> bool) -> Vec<NodeId> {
    let dom = &p.dom;
    dom.child_elements(n).filter(|&c| like(dom, c)).collect()
}

pub fn install(vm: &mut Vm) {
    let add = |vm: &mut Vm, i, attrs: &[_], methods: &[_]| {
        let proto = crate::idl::install(vm, i);
        crate::idl::members(vm, proto, attrs, methods);
    };
    add(
        vm,
        &TABLE,
        &[
            rw("caption", get_part, set_part).with(0),
            rw("tHead", get_part, set_part).with(1),
            rw("tFoot", get_part, set_part).with(2),
            ro("tBodies", |vm, c| {
                let slot = page(vm).slots.t_bodies;
                list(vm, c, &TABLE, slot, |p, n| {
                    children_like(p, n, |d, c| is_part(d, c, 3))
                })
            }),
            ro("rows", |vm, c| {
                let slot = page(vm).slots.rows;
                list(vm, c, &TABLE, slot, rows_of)
            }),
        ],
        &[
            op("createCaption", 0, create_part).with(0),
            op("createTHead", 0, create_part).with(1),
            op("createTFoot", 0, create_part).with(2),
            op("createTBody", 0, create_body),
            op("deleteCaption", 0, delete_part).with(0),
            op("deleteTHead", 0, delete_part).with(1),
            op("deleteTFoot", 0, delete_part).with(2),
            op("insertRow", 0, insert_row),
            op("deleteRow", 1, |vm, c| {
                let n = this_is(vm, c, &TABLE)?;
                let rows = rows_of(page(vm), n);
                delete_at(vm, c, &rows)
            }),
        ],
    );
    add(
        vm,
        &SECTION,
        &[ro("rows", |vm, c| {
            let slot = page(vm).slots.rows;
            list(vm, c, &SECTION, slot, |p, n| children_like(p, n, is_row))
        })],
        &[
            op("insertRow", 0, |vm, c| {
                let n = this_is(vm, c, &SECTION)?;
                let rows = children_like(page(vm), n, is_row);
                let at = place(vm, c, rows.len())?;
                insert(vm, n, "tr", rows.get(at).copied())
            }),
            op("deleteRow", 1, |vm, c| {
                let n = this_is(vm, c, &SECTION)?;
                let rows = children_like(page(vm), n, is_row);
                delete_at(vm, c, &rows)
            }),
        ],
    );
    add(
        vm,
        &ROW,
        &[
            ro("rowIndex", |vm, c| {
                let n = this_is(vm, c, &ROW)?;
                let p = page(vm);
                let up = p.dom.parent(n);
                let table = up.and_then(|u| {
                    if is_section(&p.dom, u) {
                        p.dom.parent(u)
                    } else {
                        Some(u)
                    }
                });
                let table = table.filter(|&t| p.dom.is_html(t, &local_name!("table")));
                let i = table.and_then(|t| rows_of(p, t).iter().position(|&r| r == n));
                Ok(index(i))
            }),
            ro("sectionRowIndex", |vm, c| {
                let n = this_is(vm, c, &ROW)?;
                let p = page(vm);
                let up = p
                    .dom
                    .parent(n)
                    .filter(|&u| is_section(&p.dom, u) || p.dom.is_html(u, &local_name!("table")));
                let i = up.and_then(|u| children_like(p, u, is_row).iter().position(|&r| r == n));
                Ok(index(i))
            }),
            ro("cells", |vm, c| {
                let slot = page(vm).slots.cells;
                list(vm, c, &ROW, slot, |p, n| children_like(p, n, is_cell))
            }),
        ],
        &[
            op("insertCell", 0, |vm, c| {
                let n = this_is(vm, c, &ROW)?;
                let cells = children_like(page(vm), n, is_cell);
                let at = place(vm, c, cells.len())?;
                insert(vm, n, "td", cells.get(at).copied())
            }),
            op("deleteCell", 1, |vm, c| {
                let n = this_is(vm, c, &ROW)?;
                let cells = children_like(page(vm), n, is_cell);
                delete_at(vm, c, &cells)
            }),
        ],
    );
    add(
        vm,
        &CELL,
        &[ro("cellIndex", |vm, c| {
            let n = this_is(vm, c, &CELL)?;
            let p = page(vm);
            let row = p.dom.parent(n).filter(|&r| is_row(&p.dom, r));
            let i = row.and_then(|r| children_like(p, r, is_cell).iter().position(|&x| x == n));
            Ok(index(i))
        })],
        &[],
    );
}
fn index(i: Option<usize>) -> Value {
    Value::int(i.map_or(-1, |i| i as i32))
}
fn list(
    vm: &mut Vm,
    c: &Call,
    i: &'static Interface,
    slot: Atom,
    find: fn(&Page, NodeId) -> Vec<NodeId>,
) -> Res<Value> {
    let n = this_is(vm, c, i)?;
    let Some(o) = c.this.as_object() else {
        return illegal_this(vm);
    };
    same(vm, o, slot, |vm| {
        Ok(collection(vm, Query::Other(n, Rc::new(find))))
    })
}

/// The index given to an insertion, where -1 and nothing mean the end.
fn place(vm: &mut Vm, c: &Call, len: usize) -> Res<usize> {
    let v = c.arg(vm, 0);
    let i = if v.is_undefined() {
        -1
    } else {
        conv::long(vm, v)?
    };
    match usize::try_from(i) {
        Ok(i) if i <= len => Ok(i),
        Err(_) if i == -1 => Ok(len),
        _ => off_the_end(vm),
    }
}
fn off_the_end<T>(vm: &mut Vm) -> Res<T> {
    Err(dom_error(
        vm,
        "IndexSizeError",
        "There are not so many of them.",
    ))
}
fn delete_at(vm: &mut Vm, c: &Call, all: &[NodeId]) -> Res<Value> {
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let i = conv::long(vm, v)?;
    let found = match i {
        -1 if all.is_empty() => return Ok(Value::UNDEFINED),
        -1 => all.last(),
        i => usize::try_from(i).ok().and_then(|i| all.get(i)),
    };
    let Some(&n) = found else {
        return off_the_end(vm);
    };
    page(vm).dom.remove(n);
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
fn make(vm: &mut Vm, near: NodeId, tag: &str) -> NodeId {
    let p = page(vm);
    let doc = p.dom.node(near).doc;
    p.dom.make_element(doc, kobo_dom::tree::html_name(tag))
}
fn insert(vm: &mut Vm, parent: NodeId, tag: &str, before: Option<NodeId>) -> Res<Value> {
    let n = make(vm, parent, tag);
    let v = wrap(vm, n);
    page(vm).dom.insert(n, parent, before);
    crate::changes::settle(vm)?;
    Ok(v)
}

fn get_part(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &TABLE)?;
    let found = part(&page(vm).dom, n, c.data as usize);
    Ok(wrap_or_null(vm, found))
}
/// Where a head goes: behind the caption and the columns.
fn head_place(dom: &Dom, table: NodeId) -> Option<NodeId> {
    let colgroup = local_name!("colgroup");
    dom.child_elements(table)
        .find(|&c| !is_part(dom, c, 0) && !dom.is_html(c, &colgroup))
}
fn place_of_part(dom: &Dom, table: NodeId, i: usize) -> Option<NodeId> {
    match i {
        0 => dom.first(table),
        1 => head_place(dom, table),
        _ => None,
    }
}
fn set_part(vm: &mut Vm, c: &Call) -> Res<Value> {
    let table = this_is(vm, c, &TABLE)?;
    let i = c.data as usize;
    let v = c.arg(vm, 0);
    let new = if v.is_nullish() {
        None
    } else {
        let want = if i == 0 { &CAPTION } else { &SECTION };
        let n = conv::as_node(vm, v).filter(|&n| is_a(&page(vm).dom, n, want));
        let Some(n) = n else {
            return Err(vm.type_error("This is not a part of a table."));
        };
        if !is_part(&page(vm).dom, n, i) {
            return Err(dom_error(
                vm,
                "HierarchyRequestError",
                "This is another part of a table.",
            ));
        }
        Some(n)
    };
    let dom = &mut page(vm).dom;
    let old = part(dom, table, i);
    if let Some(n) = new {
        if dom.contains(n, table) {
            return Err(dom_error(
                vm,
                "HierarchyRequestError",
                "An element cannot go into itself.",
            ));
        }
    }
    // A caption is put in anew all the same, and comes first by that.
    if old == new && old.is_some() && i != 0 {
        return Ok(Value::UNDEFINED);
    }
    if let Some(old) = old {
        dom.remove(old);
    }
    if let Some(n) = new {
        let at = place_of_part(dom, table, i).filter(|&a| a != n);
        dom.insert(n, table, at);
    }
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
fn create_part(vm: &mut Vm, c: &Call) -> Res<Value> {
    let table = this_is(vm, c, &TABLE)?;
    let i = c.data as usize;
    let dom = &page(vm).dom;
    if let Some(n) = part(dom, table, i) {
        return Ok(wrap(vm, n));
    }
    let at = place_of_part(dom, table, i);
    insert(vm, table, PARTS[i], at)
}
fn delete_part(vm: &mut Vm, c: &Call) -> Res<Value> {
    let table = this_is(vm, c, &TABLE)?;
    let dom = &mut page(vm).dom;
    if let Some(n) = part(dom, table, c.data as usize) {
        dom.remove(n);
        crate::changes::settle(vm)?;
    }
    Ok(Value::UNDEFINED)
}
fn create_body(vm: &mut Vm, c: &Call) -> Res<Value> {
    let table = this_is(vm, c, &TABLE)?;
    let p = page(vm);
    let last = children_like(p, table, |d, c| is_part(d, c, 3)).pop();
    let at = last.and_then(|b| p.dom.next(b));
    insert(vm, table, "tbody", at)
}
fn insert_row(vm: &mut Vm, c: &Call) -> Res<Value> {
    let table = this_is(vm, c, &TABLE)?;
    let rows = rows_of(page(vm), table);
    let at = place(vm, c, rows.len())?;
    if let Some(&before) = rows.get(at) {
        let parent = page(vm).dom.parent(before).unwrap_or(table);
        return insert(vm, parent, "tr", Some(before));
    }
    if let Some(&last) = rows.last() {
        let parent = page(vm).dom.parent(last).unwrap_or(table);
        return insert(vm, parent, "tr", None);
    }
    let body = children_like(page(vm), table, |d, c| is_part(d, c, 3)).pop();
    let body = match body {
        Some(b) => b,
        None => {
            let b = make(vm, table, "tbody");
            page(vm).dom.append(b, table);
            b
        }
    };
    insert(vm, body, "tr", None)
}
