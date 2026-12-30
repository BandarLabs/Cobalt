//! What is in a box with `content-visibility: hidden` is not laid out. A script
//! may still ask where it is, and from then on it is laid out like the rest,
//! only that nobody sees it and that the box around it does not grow.

use crate::page::{page, Page, Part};
use kobo_dom::NodeId;
use kobo_js::shape::QuickMap;
use kobo_js::Vm;
use std::any::Any;

/// The elements that leave out their contents, and whether a script has asked
/// for something in there.
#[derive(Default)]
struct Unseen(QuickMap<NodeId, bool>);
impl Part for Unseen {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.0.retain(|n, _| !gone(*n));
    }
}
fn all(p: &Page) -> Option<&QuickMap<NodeId, bool>> {
    let all = p.part_ref::<Unseen>().map(|u| &u.0);
    all.filter(|a| !a.is_empty())
}
/// An element has got its looks, by which it leaves out its contents or not.
pub(super) fn note(p: &mut Page, n: NodeId, skips: bool) {
    if skips {
        p.part::<Unseen>().0.entry(n).or_default();
    } else if all(p).is_some() {
        p.part::<Unseen>().0.remove(&n);
    }
}
/// Whether the contents that an element leaves out are laid out all the same.
pub(super) fn is_asked(p: &Page, n: NodeId) -> bool {
    all(p).is_some_and(|a| a.get(&n) == Some(&true))
}
/// Whether an element leaves out its contents, and nobody has asked for them.
pub(super) fn leaves_out(p: &Page, n: NodeId) -> bool {
    all(p).is_some_and(|a| a.get(&n) == Some(&false))
}
/// Whether an element is left out with others by one that it is in.
pub fn is_left_out(p: &Page, n: NodeId) -> bool {
    all(p).is_some_and(|a| crate::focus::flat_ancestors(p, n).any(|u| u != n && a.contains_key(&u)))
}
/// A script asks for the place of an element. True when it has none only since
/// it is left out, and will have one once the page is laid out again.
pub fn ask(vm: &mut Vm, n: NodeId) -> bool {
    crate::layout::refresh_for_script(vm);
    let p = page(vm);
    if all(p).is_none() || !is_left_out(p, n) {
        return false;
    }
    let ups: Vec<NodeId> = crate::focus::flat_ancestors(p, n)
        .filter(|&u| u != n && p.dom.is_element(u) && !is_asked(p, u))
        .collect();
    let new: Vec<NodeId> = ups
        .into_iter()
        .filter(|&u| crate::css::value(vm, u, "content-visibility") == "hidden")
        .collect();
    let p = page(vm);
    p.part::<Unseen>().0.extend(new.iter().map(|&u| (u, true)));
    super::restyled(p, &new);
    !new.is_empty()
}
