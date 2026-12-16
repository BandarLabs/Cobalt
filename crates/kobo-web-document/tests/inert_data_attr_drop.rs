//! Page view: an over-long `data-*` value is an inert loss only when no sheet
//! Attribute loss is either a status or a count, and which one it is depends on whether the loss can
//! affect the render. A loss the stylesheet actually mentions makes the page APPROXIMATE with its
//! `DroppedAttributes` count. A provably inert `data-*` loss leaves the page COMPLETE and shows up in
//! `inert_attribute_drops`, so "what did you throw away" has an answer without claiming the render
//! is imperfect. `truncated` used to carry both meanings, which reported a modelling shortfall as a
//! document we never fully saw.
//! or inline style mentions that attribute name. Everything else still refuses.
use kobo_web_document::{Limits, MediaContext, SupplyBudget};
fn page(sheet: &str, attrs: &str) -> kobo_web_document::style_tree::StyleTree {
    let html = format!("<!doctype html><html><head><style>{sheet}</style></head><body><span {attrs}>x</span></body></html>");
    kobo_web_document::parse_basic_style_tree(
        html.as_bytes(),
        &[],
        &Limits::DEFAULT,
        MediaContext::new(430).map(MediaContext::with_light_scheme),
        SupplyBudget::CANONICAL,
        None,
    )
}
// Above the per-attribute cap (64 KiB), so the value really is oversize. The cap was 2048 when
// these tests were written; it is 64 KiB now because real Wikipedia data-mw values reach 41 KB,
// and the document-wide attribute budget bounds the total instead.
fn big() -> String {
    "v".repeat(70 * 1024)
}
#[test]
fn unreferenced_data_attr_loss_is_inert_in_page_view() {
    let t = page("p{color:red}", &format!("data-mw='{}'", big()));
    assert!(
        !t.truncated
            && t.diagnostics.dropped_attributes == 1
            && t.diagnostics.inert_data_attributes == 1
    );
}
#[test]
fn name_prefix_of_a_longer_referenced_name_is_still_inert() {
    let t = page(
        "li::marker{content:attr(data-mw-footnote-number)}",
        &format!("data-mw='{}'", big()),
    );
    assert!(!t.truncated);
}
#[test]
fn referenced_data_attr_loss_still_refuses() {
    for sheet in [
        "span[data-mw]{color:red}",
        "span[DATA-MW=a]{color:red}",
        ".a:not([data-mw]){color:red}",
        "p{content:attr(data-mw)}",
    ] {
        let t = page(sheet, &format!("data-mw='{}'", big()));
        // A sheet that mentions the attribute makes the loss real rather than inert, so it is a
        // status: APPROXIMATE with the DroppedAttributes count, not a cut-off input.
        assert_eq!(
            t.status(),
            kobo_web_document::style_diagnostics::RenderStatus::Approximate,
            "{sheet}"
        );
        assert_eq!(t.diagnostics.inert_attribute_drops, 0, "not inert: {sheet}");
    }
}
#[test]
fn non_data_oversize_and_count_cap_still_refuse() {
    assert_eq!(
        page("p{color:red}", &format!("title='{}'", big())).status(),
        kobo_web_document::style_diagnostics::RenderStatus::Approximate
    );
    assert_eq!(
        page("p{color:red}", &format!("class='{}'", big())).status(),
        kobo_web_document::style_diagnostics::RenderStatus::Approximate
    );
    let many: String = (0..40).fold(String::new(), |mut output, i| {
        use std::fmt::Write as _;
        write!(output, "data-n{i}=a ").unwrap();
        output
    });
    assert_eq!(
        page("p{color:red}", &many).status(),
        kobo_web_document::style_diagnostics::RenderStatus::Approximate
    );
}
#[test]
fn default_entry_is_unchanged() {
    let html = format!("<!doctype html><span data-mw='{}'>x</span>", big());
    assert_eq!(
        kobo_web_document::parse_style_tree(html.as_bytes(), &[], &Limits::DEFAULT).status(),
        kobo_web_document::style_diagnostics::RenderStatus::Approximate
    );
}

#[test]
fn escaped_sheet_references_keep_conservative_refusal() {
    assert_eq!(
        page(
            r"span[data-\6dw]{color:red}",
            &format!("data-mw='{}'", big())
        )
        .status(),
        kobo_web_document::style_diagnostics::RenderStatus::Approximate
    );
}

#[test]
fn inline_style_reference_or_escape_prevents_inert_loss() {
    for style in ["content:attr(data-mw)", r"content:attr(data-\6dw)"] {
        assert_eq!(
            page(
                "p{color:red}",
                &format!("data-mw='{}' style='{style}'", big())
            )
            .status(),
            kobo_web_document::style_diagnostics::RenderStatus::Approximate
        );
    }
}
