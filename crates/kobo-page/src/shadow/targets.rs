//! Naming an element that is inside a shadow tree.
//!
//! A shadow tree may say which of its elements stands for its host. Whoever
//! names the host, such as a label, a button or a list of `aria-labelledby`,
//! then means that element, and what a script gets to see is still the host.

use crate::event::{retarget, Target};
use kobo_dom::{Dom, NodeId};

/// The outermost tree whose elements can name this one by naming a host around
/// it. The tree of the element itself when no host stands for it.
pub fn outermost(dom: &Dom, n: NodeId) -> NodeId {
    let mut at = n;
    loop {
        let root = dom.root(at);
        let Some(shadow) = dom.shadow(root) else {
            return root;
        };
        let target = shadow.reference_target.as_ref();
        if target.and_then(|id| dom.by_id(root, id)) != Some(at) {
            return root;
        }
        at = shadow.host;
    }
}
/// All elements that may name this one, in the order of the tree, with a host
/// before what is in it.
pub fn around(dom: &Dom, n: NodeId) -> Vec<NodeId> {
    let (own, top) = (dom.root(n), outermost(dom, n));
    if own == top {
        return std::iter::once(own).chain(dom.descendants(own)).collect();
    }
    let all = dom.composed_subtree(top);
    all.filter(|&x| dom.is_element(x)).collect()
}
/// What a script that has `asker` gets to see of an element it means.
pub fn seen_from(dom: &Dom, asker: NodeId, n: NodeId) -> NodeId {
    match retarget(dom, Target::Node(n), Some(asker)) {
        Target::Node(n) => n,
        Target::Obj(_) => n,
    }
}
