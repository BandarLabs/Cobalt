//! One element of a page that fills the screen, as films do.
//!
//! It lies over the page like a dialog does, see [`crate::popover::top_layer`],
//! and the program around the page makes the window as large as the screen. A
//! program that cannot, see [`crate::shell::Shell::fills_screen`], has the page
//! told so.

use crate::ask::{ask, Ask};
use crate::conv;
use crate::event::{fire, Target, BUBBLES};
use crate::idl::promised;
use crate::page::{page, wrap, Page, Part};
use crate::streams;
use kobo_dom::{LocalName, NodeId};
use kobo_js::{Call, Res, Value, Vm};
use std::any::Any;

/// What fills the screen now and what did before it, each with the frames that
/// it is in, the outermost first.
#[derive(Default)]
struct Whole(Vec<Vec<NodeId>>);
impl Part for Whole {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn nodes(&self) -> Vec<NodeId> {
        self.0.concat()
    }
}
fn now(p: &Page) -> &[NodeId] {
    let all = p.part_ref::<Whole>().and_then(|w| w.0.last());
    all.map_or(&[], Vec::as_slice)
}
/// Whether anything does.
pub fn is_on(p: &Page) -> bool {
    !now(p).is_empty()
}
pub fn is_whole(p: &Page, n: NodeId) -> bool {
    now(p).contains(&n)
}
/// Those that lie over their documents for it. A whole document already does.
pub fn over(p: &Page) -> impl Iterator<Item = NodeId> + '_ {
    let is_over = |n: &NodeId| p.dom.parent(*n).is_some_and(|up| p.dom.is_element(up));
    now(p).iter().copied().filter(is_over)
}
fn state(vm: &mut Vm) -> &mut Vec<Vec<NodeId>> {
    page(vm).states += 1;
    &mut page(vm).part::<Whole>().0
}
/// Tells each document of what is so now.
fn tell(vm: &mut Vm, all: Vec<NodeId>) {
    for n in all {
        let node = wrap(vm, n);
        crate::task::queue(
            vm,
            |vm, v| {
                let n = conv::node(vm, v)?;
                fire(vm, Target::Node(n), "fullscreenchange", BUBBLES)?;
                fire(vm, Target::Node(n), "webkitfullscreenchange", BUBBLES).map(|_| ())
            },
            node,
        );
    }
}

/// Whether a document may do it: the page in front, and a frame that its page
/// lets.
fn may(vm: &mut Vm, doc: NodeId) -> bool {
    if !crate::shell::shell(vm).fills_screen() {
        return false;
    }
    let mut doc = doc;
    while let Some(f) = crate::frame::frame_of(page(vm), doc) {
        let dom = &page(vm).dom;
        let allows = dom.attr(f, &LocalName::from("allow"));
        let allows = allows.is_some_and(|a| a.to_str().contains("fullscreen"));
        if !allows && !dom.has_attr(f, &LocalName::from("allowfullscreen")) {
            return false;
        }
        doc = dom.node(f).doc;
    }
    true
}
pub fn request(vm: &mut Vm, c: &Call) -> Res<Value> {
    promised(vm, |vm| {
        let n = conv::this_element(vm, c)?;
        let doc = page(vm).dom.node(n).doc;
        let is_there = page(vm).dom.node(n).connected;
        let is_meant = crate::ui::activation(page(vm)).1;
        if !is_there || !is_meant || !may(vm, doc) {
            fire(vm, Target::Node(n), "fullscreenerror", BUBBLES)?;
            return Err(vm.type_error("Nobody has asked for the whole screen here."));
        }
        if now(page(vm)).last() != Some(&n) {
            crate::ui::consume_activation(page(vm));
            let mut all = vec![n];
            let mut doc = doc;
            while let Some(f) = crate::frame::frame_of(page(vm), doc) {
                all.insert(0, f);
                doc = page(vm).dom.node(f).doc;
            }
            let was = state(vm);
            let is_first = was.is_empty();
            was.push(all.clone());
            if is_first {
                ask(vm, Ask::Fill(true));
            }
            tell(vm, all);
        }
        Ok(streams::resolved(vm, Value::UNDEFINED).into())
    })
}
pub fn exit(vm: &mut Vm, c: &Call) -> Res<Value> {
    promised(vm, |vm| {
        conv::this_document(vm, c)?;
        let Some(old) = state(vm).pop() else {
            return Err(vm.type_error("Nothing fills the screen."));
        };
        if !is_on(page(vm)) {
            ask(vm, Ask::Fill(false));
        }
        tell(vm, old);
        Ok(streams::resolved(vm, Value::UNDEFINED).into())
    })
}
/// Somebody has left the whole screen, whatever the page thinks of it.
pub fn leave(vm: &mut Vm) {
    if is_on(page(vm)) {
        let all = std::mem::take(state(vm));
        tell(vm, all.concat());
    }
}
/// What was taken out of a page fills nothing any more.
pub fn removed(vm: &mut Vm, top: NodeId) {
    let p = page(vm);
    let gone = |n: &NodeId| *n == top || p.dom.ancestors(*n).any(|a| a == top);
    if now(p).iter().any(gone) {
        let all = std::mem::take(state(vm)).concat();
        let left = all.into_iter().filter(|&n| page(vm).dom.node(n).connected);
        let left = left.collect();
        ask(vm, Ask::Fill(false));
        tell(vm, left);
    }
}

/// `fullscreenElement`, and with other numbers whether there is one, or could be.
pub fn element(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = conv::this_document(vm, c)?;
    let p = page(vm);
    let own = now(p).iter().rev().copied();
    let own = own.into_iter().find(|&n| p.dom.node(n).doc == doc);
    Ok(match (c.data, own) {
        (2, _) => Value::bool(may(vm, doc)),
        (1, own) => Value::bool(own.is_some()),
        (_, Some(n)) => wrap(vm, n),
        (_, None) => Value::NULL,
    })
}
