//! The ext-selectors UA-replacement audit refuses elements whose UA defaults this engine does not
//! model. That refusal is a fact about the ELEMENT, not about a CSS declaration, so it has its own
//! reason and its own per-element tally: the count has to say which defaults are worth modelling
//! next ("324 sup, 70 tr, 59 td, 29 img"), not one undifferentiated total. Where the audit really
//! does ask whether an author declaration replaced a UA default (h1/h4/blockquote/code families),
//! `CssDeclaration` is still the honest reason and these tests pin both sides of that line.
use kobo_web_document::{
    parse_style_tree_with_inline_sheets_and_selectors as ext,
    style_diagnostics::RefusalReason as R, style_diagnostics::RenderStatus, Limits, SupplyBudget,
};

fn parse(html: &str) -> kobo_web_document::style_tree::StyleTree {
    ext(
        html.as_bytes(),
        &[],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
    )
}

#[test]
fn an_unmodelled_element_default_is_named_after_the_element() {
    // No stylesheet and no style attribute anywhere: nothing about a declaration can be wrong.
    let t = parse("<!doctype html><p>x</p><q>y</q>");
    assert!(t.unsupported);
    assert_eq!(t.diagnostics.count(R::UnmodelledElementDefault), 1);
    assert_eq!(
        t.diagnostics.count(R::CssDeclaration),
        0,
        "no declaration is involved"
    );
    assert_eq!(
        t.diagnostics.unmodelled_element_default_counts(),
        vec![("q", 1)]
    );
    assert_eq!(t.status(), RenderStatus::Approximate);
    assert_eq!(
        t.approximation_counts(),
        vec![(R::UnmodelledElementDefault, 1)],
        "the page is approximate for exactly one attributable reason"
    );
}

#[test]
fn the_tally_groups_by_element_most_frequent_first() {
    let t =
        parse("<!doctype html><p>x</p><sup>1</sup><sup>2</sup><sup>3</sup><img src=\"data:,a\">");
    assert_eq!(t.diagnostics.count(R::UnmodelledElementDefault), 4);
    assert_eq!(
        t.unmodelled_element_default_counts(),
        vec![("sup", 3), ("img", 1)],
        "sorted by count, so the list reads as a coverage priority"
    );
}

#[test]
fn an_author_declaration_that_replaces_a_ua_default_is_still_a_declaration_question() {
    // h1 is in the audited family, not the unmodelled list: the audit asks whether an author
    // declaration replaced the UA default it cannot model, and with no author CSS it cannot.
    let t = parse("<!doctype html><h1>t</h1>");
    assert!(t.unsupported);
    assert_eq!(t.diagnostics.count(R::CssDeclaration), 1);
    assert_eq!(t.diagnostics.count(R::UnmodelledElementDefault), 0);
    assert!(t.diagnostics.unmodelled_element_default_counts().is_empty());
    // With the declarations the audit asks for, the page is not refused at all.
    let t = parse("<!doctype html><h1 style=\"font-size:2em;font-weight:700;margin:0\">t</h1>");
    assert!(!t.unsupported, "{:?}", t.approximation_counts());
}

#[test]
fn a_page_without_either_refuses_nothing() {
    let t = parse("<!doctype html><p>x</p><div>y</div>");
    assert!(!t.unsupported);
    assert_eq!(t.status(), RenderStatus::Complete);
    assert!(t.diagnostics.unmodelled_element_default_counts().is_empty());
}
