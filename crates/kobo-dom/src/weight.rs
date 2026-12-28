//! Roughly how many bytes the document takes, and what happens when it has
//! grown as large as it may.
//!
//! What is made is counted as it comes, and nothing is taken off when it goes:
//! whoever owns the document asks for [`Dom::weigh`] once in a while and starts
//! again from there. Counting is not worth more care than that.

use crate::{Data, Dom, NodeId};
use html5ever::local_name;

/// An element in the page, with the style, the box and the place on the page
/// it gets, and one that is in no page. Found by measuring pages of nothing
/// but elements, and made smaller by what the narrow pointers of the reader
/// save.
pub const ELEMENT: usize = 1500;
const LOOSE: usize = 300;
/// Any other node, without its text, and one that is shown.
pub const NODE: usize = 150;
const SHOWN: usize = 900;
/// What a letter takes once it has a place in a line.
const LETTER: usize = 12;
/// An attribute, without its value.
pub const ATTRIBUTE: usize = 60;

impl Data {
    /// What it takes when it has a place on the page or not.
    pub(crate) fn weigh(&self, shown: bool) -> usize {
        match self {
            Data::Free(_) => std::mem::size_of::<crate::Node>(),
            Data::Element(e) => {
                let attrs = e.attrs.iter().map(|a| ATTRIBUTE + a.value.bytes());
                attrs.sum::<usize>() + if shown { ELEMENT } else { LOOSE }
            }
            Data::Text(t) if shown => SHOWN + t.bytes() * LETTER,
            Data::Text(t) | Data::CData(t) | Data::Comment(t) => NODE + t.bytes(),
            Data::Instruction(i) => NODE + i.0.bytes() + i.1.bytes(),
            Data::Attr { value, .. } => NODE + value.bytes(),
            Data::Document(_) | Data::Doctype(_) | Data::Fragment(_) => NODE,
        }
    }
}
impl Dom {
    /// The text of a script or a style sheet has no place in a line.
    fn is_shown(&self, n: &crate::Node) -> bool {
        n.connected
            && !n.parent.is_some_and(|p| {
                self.is_html(p, &local_name!("script")) || self.is_html(p, &local_name!("style"))
            })
    }
    /// Notes that a node has come into the page.
    pub(crate) fn grow_shown(&mut self, id: NodeId) {
        let n = self.node(id);
        if self.is_shown(n) {
            self.grown += n.data.weigh(true) - n.data.weigh(false);
        }
    }
    /// Notes that so many letters have come to a text.
    pub(crate) fn grow_text(&mut self, id: NodeId, letters: usize) {
        let shown = self.is_shown(self.node(id));
        self.grown += letters * if shown { LETTER } else { 1 };
    }
    /// Everything in the document and beside it, counted anew.
    pub fn weigh(&self) -> usize {
        let nodes: usize = self.all().map(|n| n.data.weigh(self.is_shown(n))).sum();
        let touches = self.touches.all.len() * std::mem::size_of::<crate::Touch>();
        let changes = self.changes.iter().map(|c| match c {
            crate::Change::Attribute { old, new, .. } => [old, new]
                .map(|t| t.as_ref().map_or(0, crate::Text::bytes))
                .iter()
                .sum(),
            crate::Change::Data { old, .. } => old.bytes(),
            _ => 0,
        });
        let changes =
            self.changes.len() * std::mem::size_of::<crate::Change>() + changes.sum::<usize>();
        nodes + touches + changes
    }
    /// Whether there is no room for more. Whoever makes nodes in a long loop
    /// asks, and calls [`Dom::cut_short`] when it stops for that.
    #[inline]
    pub fn is_full(&self) -> bool {
        self.grown > self.room
    }
    /// Notes that something was left out for want of room, so that nobody goes
    /// on as if all were there.
    pub fn cut_short(&mut self) {
        self.is_cut = true;
    }
}
