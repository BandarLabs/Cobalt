//! Markup that arrives late: what is in `<template for="x">` goes to the place
//! that `<?marker name="x">`, or `<?start name="x">` and `<?end>`, keep for it.

use crate::local_name;
use crate::stream::Place;
use crate::text::Text;
use crate::tree::{Data, Dom, NodeId};

/// A place that is being filled, from the start tag of the template to its end.
pub(crate) struct Patch {
    pub template: NodeId,
    /// The contents the template would have, which is where the parser believes
    /// to put things.
    pub contents: NodeId,
    parent: NodeId,
    before: Option<NodeId>,
    /// The instructions that go when it is done.
    marks: Vec<NodeId>,
}
impl Patch {
    /// Where the next thing goes: in front of the mark, or last if a script has
    /// taken that elsewhere.
    pub fn place(&self, dom: &Dom) -> (NodeId, Option<NodeId>) {
        let there = |&b: &NodeId| dom.parent(b) == Some(self.parent);
        (self.parent, self.before.filter(there))
    }
    pub fn finish(self, dom: &mut Dom) {
        for m in self.marks {
            if dom.parent(m).is_some() {
                dom.remove(m);
            }
        }
    }
    pub fn held(&self) -> impl Iterator<Item = NodeId> + '_ {
        [self.template, self.contents, self.parent]
            .into_iter()
            .chain(self.before)
            .chain(self.marks.iter().copied())
    }
}

fn is(dom: &Dom, n: NodeId, target: &str) -> bool {
    matches!(&dom.node(n).data, Data::Instruction(b) if b.0.eq_str(target))
}
fn name_of(dom: &Dom, n: NodeId) -> Option<Text> {
    let Data::Instruction(b) = &dom.node(n).data else {
        return None;
    };
    if !b.0.eq_str("marker") && !b.0.eq_str("start") {
        return None;
    }
    let all = crate::instruction::attributes(&b.1);
    all.into_iter()
        .find(|a| a.0.eq_str("name"))
        .map(|a| a.1)
        .filter(|t| !t.is_empty())
}

impl Dom {
    /// Remembers an instruction by the name it has now, so that looking for a
    /// place does not mean looking through the page.
    pub(crate) fn note_mark(&mut self, n: NodeId) {
        if let Some(name) = name_of(self, n) {
            let all = self.marks.entry(name).or_default();
            if !all.contains(&n) {
                all.push(n);
            }
        }
    }
    /// What says where the place of a name is, the first below `scope`.
    fn mark_for(&self, scope: NodeId, name: &Text) -> Option<NodeId> {
        let all = self.marks.get(name)?.iter().copied();
        // Names change and nodes go without a word about it.
        let all =
            all.filter(|&n| !self.is_free(n.raw()) && name_of(self, n).as_ref() == Some(name));
        let below = all.filter(|&n| self.contains(scope, n));
        below.min_by(|&a, &b| self.order(a, b))
    }
    /// Where the place for a template that stands in the page has to be, and
    /// its name. What stands right in the body may be for the head too.
    fn wanted_by(&self, template: NodeId) -> Option<(NodeId, Text)> {
        let name = self.attr(template, &local_name!("for"));
        let name = name.filter(|t| !t.is_empty())?.clone();
        let parent = self.parent(template)?;
        let up = self.parent(parent).filter(|&up| {
            let doc = self.node(parent).doc;
            self.is_html(parent, &local_name!("body")) && self.document_element(doc) == Some(up)
        });
        Some((up.unwrap_or(parent), name))
    }
    /// The node that the place kept for a template is in.
    pub fn place_for(&self, template: NodeId) -> Option<NodeId> {
        let (scope, name) = self.wanted_by(template)?;
        self.parent(self.mark_for(scope, &name)?)
    }
    /// Empties that place. Also gives the instructions around it, which are to
    /// go once it is filled.
    pub fn open_place_for(&mut self, template: NodeId) -> Option<(Place, Vec<NodeId>)> {
        let (scope, name) = self.wanted_by(template)?;
        let patch = self.begin_patch(scope, &name, (template, template))?;
        let place = Place {
            parent: patch.parent,
            before: patch.before,
        };
        Some((place, patch.marks))
    }
    /// The first place of a name below `scope`, emptied for what is to come.
    pub(crate) fn begin_patch(
        &mut self,
        scope: NodeId,
        name: &Text,
        (template, contents): (NodeId, NodeId),
    ) -> Option<Patch> {
        let mut all = self.marks.remove(name)?;
        // Names change and nodes go without a word about it.
        all.retain(|&n| !self.is_free(n.raw()) && name_of(self, n).as_ref() == Some(name));
        let below = all.iter().copied().filter(|&n| self.contains(scope, n));
        let first = below.min_by(|&a, &b| self.order(a, b));
        all.retain(|&n| Some(n) != first);
        if !all.is_empty() {
            self.marks.insert(name.clone(), all);
        }
        let first = first?;
        let mut patch = Patch {
            template,
            contents,
            parent: self.parent(first)?,
            before: Some(first),
            marks: vec![first],
        };
        if is(self, first, "marker") {
            return Some(patch);
        }
        patch.before = None;
        let (mut old, mut open) = (Vec::new(), 0);
        let mut at = self.next(first);
        while let Some(n) = at {
            if is(self, n, "end") {
                if open == 0 {
                    patch.before = Some(n);
                    patch.marks.push(n);
                    break;
                }
                open -= 1;
            } else if is(self, n, "start") {
                open += 1;
            }
            old.push(n);
            at = self.next(n);
        }
        for n in old {
            self.remove(n);
        }
        Some(patch)
    }
}
