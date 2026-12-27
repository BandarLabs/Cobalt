//! A paper's markup as a tree.
//!
//! The scanner the workspace shares walks a document once, from front to
//! back. A paper has to be read out of order: its figures are often given
//! after its text and belong beside the sentence that mentions them. So the
//! walk is kept here, borrowing its words from the text it was read from.

use kobo_xml::{scan, split_name, Event};
use std::borrow::Cow;
use std::fmt::Write as _;

#[derive(Debug, Default)]
pub struct Element<'a> {
    pub name: &'a str,
    attributes: &'a str,
    pub parts: Vec<Part<'a>>,
}

#[derive(Debug)]
pub enum Part<'a> {
    Element(Element<'a>),
    Text(Cow<'a, str>),
}

impl<'a> Element<'a> {
    /// An attribute's value, whatever prefix the document gives its name.
    pub fn attribute(&self, want: &str) -> String {
        for prefix in ["", "xlink:"] {
            if let Some(value) = kobo_xml::attribute(self.attributes, &format!("{prefix}{want}")) {
                return value;
            }
        }
        String::new()
    }

    pub fn children(&self) -> impl Iterator<Item = &Element<'a>> {
        self.parts.iter().filter_map(|part| match part {
            Part::Element(element) => Some(element),
            Part::Text(_) => None,
        })
    }

    pub fn child(&self, name: &str) -> Option<&Element<'a>> {
        self.children().find(|child| child.name == name)
    }

    /// The element these names lead to, each inside the one before it.
    pub fn at(&self, path: &[&str]) -> Option<&Element<'a>> {
        path.iter().try_fold(self, |at, name| at.child(name))
    }

    /// Every element inside this one, in the order they were written.
    pub fn all(&self) -> Vec<&Element<'a>> {
        let mut found = Vec::new();
        self.gather(&mut found);
        found
    }

    fn gather<'t>(&'t self, found: &mut Vec<&'t Element<'a>>) {
        for child in self.children() {
            found.push(child);
            child.gather(found);
        }
    }

    pub fn first(&self, name: &str) -> Option<&Element<'a>> {
        self.children().find_map(|child| {
            if child.name == name {
                Some(child)
            } else {
                child.first(name)
            }
        })
    }

    /// Every word inside, one space apart.
    pub fn words(&self) -> String {
        let mut raw = String::new();
        self.raw(&mut raw);
        raw.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    pub fn raw(&self, out: &mut String) {
        for part in &self.parts {
            match part {
                Part::Text(text) => out.push_str(text),
                Part::Element(element) => element.raw(out),
            }
        }
    }
}

/// Writes out the space between two tags as a character of its own.
///
/// The scanner leaves out text that is only white, which is right for a feed
/// and wrong here: "<i>Homo</i> <i>sapiens</i>" would lose its space. A line
/// break stays a line break, because the files are folded in places where
/// there is no space to be read.
fn spaced(source: &str) -> String {
    let mut out = String::with_capacity(source.len() + source.len() / 32);
    let mut rest = source;
    while let Some(at) = rest.find('>') {
        let (tag, after) = rest.split_at(at + 1);
        out.push_str(tag);
        let text = after.trim_start();
        let white = &after[..after.len() - text.len()];
        if !white.is_empty() && text.starts_with('<') {
            // Thin and unbreakable spaces between two tags are meant.
            let kept = white
                .chars()
                .find(|character| !character.is_ascii())
                .unwrap_or(if white.contains('\n') { '\n' } else { ' ' });
            let _ = write!(out, "&#{};", u32::from(kept));
            rest = text;
        } else {
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// A document ready to be made a tree. It owns the words the tree borrows.
pub struct Source(String);

impl Source {
    pub fn new(markup: &str) -> Self {
        Self(spaced(markup))
    }

    /// The document. One that stops short gives the part that came.
    pub fn tree(&self) -> Element<'_> {
        let mut decoded = Vec::new();
        let mut events = Vec::new();
        scan(&self.0, &mut decoded, |event| events.push(event));
        let mut open = vec![Element::default()];
        for event in events {
            match event {
                Event::Open { name, attributes } => open.push(Element {
                    name: split_name(name).1,
                    attributes,
                    parts: Vec::new(),
                }),
                Event::Text(text) => add(&mut open, Part::Text(Cow::Borrowed(text))),
                Event::Owned(at) => {
                    let text = decoded.get_mut(at).map(std::mem::take).unwrap_or_default();
                    add(&mut open, Part::Text(Cow::Owned(text)));
                }
                Event::Close { .. } => close(&mut open),
            }
        }
        while open.len() > 1 {
            close(&mut open);
        }
        open.pop().unwrap_or_default()
    }
}

fn add<'a>(open: &mut [Element<'a>], part: Part<'a>) {
    if let Some(element) = open.last_mut() {
        element.parts.push(part);
    }
}

fn close(open: &mut Vec<Element<'_>>) {
    // The outermost is the document itself, which nothing closes.
    if open.len() > 1 {
        if let Some(done) = open.pop() {
            add(open, Part::Element(done));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_space_between_two_tags_is_kept_and_a_fold_is_told_from_it() {
        let source = Source::new("<p><i>Homo</i> <i>sapiens</i>\n<b>x</b></p>");
        let tree = source.tree();
        let mut raw = String::new();
        tree.raw(&mut raw);
        assert_eq!(raw, "Homo sapiens\nx");
    }

    #[test]
    fn a_document_cut_short_gives_the_part_that_came() {
        let source = Source::new("<article><body><p>One &amp; two</p><p>Three <b>fo");
        let tree = source.tree();
        assert_eq!(tree.words(), "One & twoThree fo");
        assert!(tree.at(&["article", "body", "p"]).is_some());
    }

    #[test]
    fn a_stray_closing_tag_does_not_close_the_document() {
        let source = Source::new("</p></p><p id=\"a\" xlink:href=\"b\">x</p>");
        let tree = source.tree();
        let p = tree.child("p").expect("a paragraph");
        assert_eq!(
            (p.attribute("id"), p.attribute("href")),
            ("a".into(), "b".into())
        );
        assert_eq!(p.attribute("none"), "");
    }

    #[test]
    fn a_prefix_does_not_hide_a_name() {
        let source = Source::new("<mml:math><mml:mi>x</mml:mi></mml:math>");
        assert!(source.tree().first("mi").is_some());
    }
}
