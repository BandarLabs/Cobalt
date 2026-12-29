//! Taking back what was typed, in text fields and in editable elements.
//!
//! Before an edit the field's text, or a copy of what is in the element, is
//! put aside. Letters typed one after another go together.

use crate::editing;
use crate::field;
use crate::page::{page, Page, Part};
use kobo_dom::range::Point;
use kobo_dom::{Dom, NodeId, Text};
use kobo_js::{Res, Value, Vm};
use std::any::Any;

/// How much is remembered, and how large an element may be for that: a copy is
/// made each time, and memory is short where this runs.
const MOMENTS: usize = 50;
const NODES: usize = 4000;

enum What {
    Field(Text, u32, u32),
    /// A copy of the children, and the way from the element to each end of the
    /// selection, as there is no telling which nodes will be there.
    Element(NodeId, Vec<u32>, Vec<u32>),
}
struct Moment {
    of: NodeId,
    what: What,
}
#[derive(Default)]
struct History {
    past: Vec<Moment>,
    future: Vec<Moment>,
    /// Where the last letter was typed, and where the caret was after it.
    typed: Option<(NodeId, Point)>,
}
impl Part for History {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn nodes(&self) -> Vec<NodeId> {
        let all = self.past.iter().chain(&self.future);
        all.filter_map(|m| match m.what {
            What::Element(copy, ..) => Some(copy),
            What::Field(..) => None,
        })
        .collect()
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.past.retain(|m| !gone(m.of));
        self.future.retain(|m| !gone(m.of));
        self.typed.take_if(|(n, at)| gone(*n) || gone(at.0));
    }
}

fn way_to(dom: &Dom, top: NodeId, at: Point) -> Vec<u32> {
    let mut way = vec![at.1];
    let mut n = at.0;
    while n != top {
        way.push(dom.index_of(n));
        match dom.parent(n) {
            Some(p) => n = p,
            None => break,
        }
    }
    way.reverse();
    way
}
fn follow(dom: &Dom, top: NodeId, way: &[u32]) -> Point {
    let mut n = top;
    let (last, steps) = way.split_last().unwrap_or((&0, &[]));
    for &i in steps {
        match dom.child_at(n, i) {
            Some(c) => n = c,
            None => break,
        }
    }
    (n, (*last).min(dom.length(n)))
}
fn now(vm: &mut Vm, n: NodeId) -> Option<Moment> {
    if field::is_field(page(vm), n) {
        let (text, start, end) = field::content(page(vm), n);
        let what = What::Field(text, start, end);
        return Some(Moment { of: n, what });
    }
    let (_, a, b) = editing::place(vm).filter(|p| p.0 == n)?;
    let dom = &mut page(vm).dom;
    if dom.descendants(n).nth(NODES).is_some() {
        return None;
    }
    let (a, b) = (way_to(dom, n, a), way_to(dom, n, b));
    // The copy is kept where nothing comes to life, or the page would hear of
    // elements of its own that are never seen.
    let doc = dom.node(n).doc;
    let aside = dom.template_owner(doc);
    let copy = dom.clone_node(n, Some(aside), true);
    let what = What::Element(copy, a, b);
    Some(Moment { of: n, what })
}
fn caret(vm: &mut Vm, n: NodeId) -> Option<Point> {
    if field::is_field(page(vm), n) {
        let (_, start, end) = field::content(page(vm), n);
        return (start == end).then_some((n, end));
    }
    let (_, a, b) = editing::place(vm)?;
    (a == b).then_some(a)
}

/// An edit is about to happen in a field or an editable element.
pub fn before_edit(vm: &mut Vm, n: NodeId, typing: bool) {
    let at = caret(vm, n);
    let h = page(vm).part::<History>();
    let goes_on = typing && h.typed.is_some() && h.typed == at.map(|a| (n, a));
    h.future.clear();
    if goes_on {
        return;
    }
    h.typed = None;
    match now(vm, n) {
        Some(m) => {
            let h = page(vm).part::<History>();
            h.past.push(m);
            if h.past.len() > MOMENTS {
                h.past.remove(0);
            }
        }
        // What came before cannot be brought back over a gap.
        None => page(vm).part::<History>().past.retain(|m| m.of != n),
    }
}
pub fn after_edit(vm: &mut Vm, n: NodeId, typing: bool) {
    let at = caret(vm, n).filter(|_| typing);
    page(vm).part::<History>().typed = at.map(|a| (n, a));
}

pub fn can(p: &mut Page, n: NodeId, redo: bool) -> bool {
    let h = p.part::<History>();
    let list = if redo { &h.future } else { &h.past };
    list.iter().any(|m| m.of == n)
}
/// Takes back the last edit in a field or element, or does it again. The page
/// hears of it even when there is nothing to take back.
pub fn go(vm: &mut Vm, n: NodeId, redo: bool, by_script: bool) -> Res<bool> {
    let input = if redo { "historyRedo" } else { "historyUndo" };
    if !by_script && !editing::ask(vm, n, input, Value::NULL, Value::NULL, &[])? {
        return Ok(false);
    }
    let h = page(vm).part::<History>();
    h.typed = None;
    let list = if redo { &mut h.future } else { &mut h.past };
    let found = list.iter().rposition(|m| m.of == n).map(|i| list.remove(i));
    let done = found.is_some();
    if let Some(m) = found {
        let here = now(vm, n);
        let h = page(vm).part::<History>();
        let other = if redo { &mut h.past } else { &mut h.future };
        other.extend(here);
        match m.what {
            What::Field(text, start, end) => field::restore(vm, n, &text, start, end),
            What::Element(copy, a, b) => {
                let dom = &mut page(vm).dom;
                let doc = dom.node(n).doc;
                dom.adopt(copy, doc);
                while let Some(c) = dom.child_at(n, 0) {
                    dom.remove(c);
                }
                while let Some(c) = dom.child_at(copy, 0) {
                    dom.append(c, n);
                }
                let (a, b) = (follow(dom, n, &a), follow(dom, n, &b));
                crate::selection::mark(vm, a, b);
                crate::changes::settle(vm)?;
            }
        }
    }
    if done || !by_script {
        editing::told(vm, n, input, Value::NULL, Value::NULL)?;
    }
    Ok(done)
}
