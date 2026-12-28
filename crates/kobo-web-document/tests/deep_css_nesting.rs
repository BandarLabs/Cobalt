//! Grouping rules may nest as deeply as a stylesheet likes. The page view's
//! filter used to call itself once per level, so 240 KB of `@media all{` ended
//! the app. A stack overflow aborts the whole test program, so when one of
//! these regresses the run stops without naming it: run them one at a time.

use kobo_web_document::{
    basic_page::{prefilter_data_sheets_for_basic, prefilter_linked_sheet_for_basic},
    parse_basic_style_tree,
    style_tree::StyleTree,
    Limits, MediaContext, SupplyBudget,
};

/// Nested groups the engine's own CSS parser reads into. It skips the rest.
const LIMIT: usize = 16;
const DEEP: usize = 20_000;
const PAGE: &str = "<!doctype html><link rel=stylesheet href=a.css><p>x</p>";

fn nested(open: &str, levels: usize, rule: &str) -> String {
    format!("{}{rule}{}", open.repeat(levels), "}".repeat(levels))
}

fn filtered(css: &str) -> String {
    let (out, _) = prefilter_linked_sheet_for_basic(PAGE.as_bytes(), css.as_bytes(), 536);
    String::from_utf8(out).unwrap()
}

fn styled(html: &str, sheets: &[Vec<u8>]) -> StyleTree {
    parse_basic_style_tree(
        html.as_bytes(),
        sheets,
        &Limits::DEFAULT,
        MediaContext::new(536),
        SupplyBudget::CANONICAL,
        None,
    )
}

fn paragraph_colour(tree: &StyleTree) -> u32 {
    let paragraph = tree.nodes.iter().find(|node| node.tag == "p").unwrap();
    paragraph.style.color
}

#[test]
fn a_linked_sheet_of_deeply_nested_groups_does_not_overflow_the_filter() {
    for group in ["@media all{", "@supports (color:red){", "@layer a{"] {
        let css = nested(group, DEEP, "p{color:red}");
        assert_eq!(filtered(&css), css, "{group}");
    }
}

#[test]
fn an_embedded_sheet_of_deeply_nested_groups_does_not_overflow_the_filter() {
    // Each piece is a multiple of three bytes, so its base64 can be repeated:
    // `.zz {color:red}`, `@media all {`, `p {color:red}` and three braces.
    // The first rule matches nothing here. Dropping it is what makes the
    // filter write the sheet back rather than leave the page alone.
    let levels = DEEP.next_multiple_of(3);
    let sheet = format!(
        "{}{}{}",
        "QG1lZGlhIGFsbCB7".repeat(levels),
        "cCB7Y29sb3I6cmVkfSAg",
        "fX19".repeat(levels / 3)
    );
    let page = |head: &str| {
        format!(
            "<!doctype html><link rel=stylesheet href='data:text/css;base64,{head}{sheet}'><p>x</p>"
        )
    };
    let input = page("Lnp6IHtjb2xvcjpyZWR9");
    let (out, stats) = prefilter_data_sheets_for_basic(input.as_bytes(), 536);
    assert_eq!(stats.rules_dropped, 1);
    assert_eq!(String::from_utf8(out).unwrap(), page(""));
}

#[test]
fn a_deeply_nested_sheet_leaves_the_rest_of_the_page_styled() {
    let deep = nested("@media all{", DEEP, "p{color:lime}");
    let sheet = filtered(&format!("p{{color:red}}{deep}"));
    let linked = styled(PAGE, &[sheet.into_bytes()]);
    assert_eq!(paragraph_colour(&linked), 0xff_00_00);
    // A `style` element reaches the CSS parser without passing the filter.
    let inline = styled(
        &format!("<!doctype html><style>p{{color:red}}{deep}</style><p>x</p>"),
        &[],
    );
    assert_eq!(paragraph_colour(&inline), 0xff_00_00);
}

#[test]
fn the_filter_works_on_every_level_the_css_parser_reads() {
    let rules = ".absent{color:lime}p{color:red}";
    let kept = nested("@media all{", LIMIT, "p{color:red}");
    assert_eq!(filtered(&nested("@media all{", LIMIT, rules)), kept);
    let tree = styled(PAGE, &[kept.into_bytes()]);
    assert_eq!(paragraph_colour(&tree), 0xff_00_00);

    let unread = nested("@media all{", LIMIT + 1, rules);
    assert_eq!(filtered(&unread), unread);
    // A group that can never match is still dropped whole at that depth.
    let never = nested("@media all{", LIMIT, "@media print{p{color:lime}}");
    assert_eq!(filtered(&never), nested("@media all{", LIMIT, ""));
}
