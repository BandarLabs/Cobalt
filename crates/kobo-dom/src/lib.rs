//! The live document behind a page whose scripts run.
//!
//! [`tree`] is the document and everything that may be done to it, [`parse`]
//! fills it from HTML a piece at a time, and [`write`] turns it back into HTML,
//! which is how the page reaches the part of Browse that lays it out.

mod attributes;
mod choosing;
pub mod instruction;
pub mod parse;
mod patch;
mod plain;
pub mod range;
pub mod select;
pub mod stream;
pub mod text;
pub mod token;
pub mod tree;
pub mod weight;
pub mod write;
pub mod write_xml;
pub mod xml;

pub mod xpath;

pub use attributes::Attributes;
pub use html5ever::{local_name, ns, LocalName, Namespace, Prefix, QualName};
pub use text::{is_space, Text};
pub use tree::{
    Attribute, Change, CustomState, Data, Definition, DocumentData, Dom, DomError, DomResult,
    Element, Near, Node, NodeId, Quirks, Registry, Shadow, SlotAssignment, Touch, NO_REGISTRY,
    PAGE_REGISTRY,
};

#[cfg(test)]
mod tests;
