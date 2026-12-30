//! `<meta name=color-scheme>`: whether a page is made to be dark, said before
//! any of its sheets are there.

use super::cascade::{self, styles};
use crate::page::{page, Page, Part};
use kobo_dom::{local_name, NodeId};
use kobo_js::Vm;
use std::any::Any;

/// Every `meta` that has ever said it. Hardly a page has more than one, so all
/// of them are looked at when somebody asks.
#[derive(Default)]
struct Said(Vec<NodeId>);
impl Part for Said {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.0.retain(|n| !gone(*n));
    }
}

/// A `meta` came into a page or says something else than before.
pub fn meta(vm: &mut Vm, n: NodeId) {
    let p = page(vm);
    let is_said = p.part_ref::<Said>().is_some_and(|s| s.0.contains(&n));
    if !is_said && !is_one(p, n) {
        return;
    }
    if !is_said {
        p.part::<Said>().0.push(n);
    }
    let doc = p.dom.node(n).doc;
    changed(vm, doc);
}
/// Something was taken out of a page.
pub fn removed(vm: &mut Vm, top: NodeId) {
    let p = page(vm);
    let Some(said) = p.part_ref::<Said>() else {
        return;
    };
    let is_in = |n: &NodeId| *n == top || p.dom.ancestors(*n).any(|a| a == top);
    if said.0.iter().any(is_in) {
        let doc = p.dom.node(top).doc;
        changed(vm, doc);
    }
}
fn changed(vm: &mut Vm, doc: NodeId) {
    for n in cascade::forget_in(page(vm), doc) {
        styles(vm).turn(n);
    }
    page(vm).tasks.draw();
}
fn is_one(p: &Page, n: NodeId) -> bool {
    let name = p.dom.attr(n, &local_name!("name"));
    name.is_some_and(|t| t.eq_ignore_case("color-scheme"))
}
/// What the first `meta` in the document of a node that says anything sensible
/// says, as `color-scheme` would.
pub fn of(p: &Page, n: NodeId) -> Option<String> {
    let said = &p.part_ref::<Said>()?.0;
    let doc = p.dom.node(n).doc;
    let all = said
        .iter()
        .filter(|&&n| p.dom.root(n) == doc && is_one(p, n));
    let all = all.filter_map(|&n| {
        let content = p.dom.attr(n, &local_name!("content"))?;
        let grammar = super::props::grammar_of("color-scheme")?;
        Some((n, super::grammar::parse(grammar, &content.to_str())?))
    });
    let first = all.min_by(|a, b| p.dom.order(a.0, b.0));
    first.map(|f| f.1.text())
}
