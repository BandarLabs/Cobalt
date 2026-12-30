//! Asking whether an element is one of a few kinds.
//!
//! A selector is a language of its own and takes longer to read than to
//! answer. The same dozen are asked of every element of a page, and reading
//! them each time was four fifths of the work of finding an article. Each is
//! read once here and kept.

use dom_query::{Matcher, NodeRef};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

thread_local! {
    static READ: RefCell<HashMap<&'static str, Option<Rc<Matcher>>>> = RefCell::default();
}

pub(crate) trait Matching {
    /// Whether this is an element `selector` picks out. The selector is one
    /// written in the program, so that what is kept has an end to it.
    fn is_any_of(&self, selector: &'static str) -> bool;
}

impl Matching for NodeRef<'_> {
    fn is_any_of(&self, selector: &'static str) -> bool {
        let matcher = READ.with_borrow_mut(|read| {
            read.entry(selector)
                .or_insert_with(|| Matcher::new(selector).ok().map(Rc::new))
                .clone()
        });
        matcher.is_some_and(|matcher| self.is_match(&matcher))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dom_query::Document;

    #[test]
    fn a_selector_asked_again_answers_as_it_did() {
        let page = Document::from("<div><p>One</p><figure><p>Two</p></figure></div>");
        let paragraphs = page.select("p");
        for _ in 0..2 {
            let inside: Vec<bool> = paragraphs
                .nodes()
                .iter()
                .map(|node| node.is_any_of("figure *, h1"))
                .collect();
            assert_eq!(inside, [false, true]);
        }
        assert!(!paragraphs.nodes()[0].is_any_of("p["), "not a selector");
    }
}
