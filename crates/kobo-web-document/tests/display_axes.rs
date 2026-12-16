//! The CSS display pair, split: `Display` is the value the cascade parses, `Display::outer()` is
//! how the box participates in its parent's formatting context, and `BoxKind` is the inner axis.
//! `inline-flex` is the case that forced the split: it is a flex container (inner) that is
//! inline-level (outer), and treating it as a plain block-level flex container made it fill its
//! containing block instead of shrink-to-fitting. The match in `outer()` is exhaustive on purpose,
//! so the next display value has to declare its axis rather than inherit a wildcard.
use kobo_web_document::computed_style::{Display, Outer};

#[test]
fn the_outer_axis_of_each_display_value() {
    for (display, expected) in [
        (Display::Block, Outer::Block),
        (Display::ListItem, Outer::Block),
        (Display::Flex, Outer::Block),
        (Display::Table, Outer::Block),
        (Display::TableRow, Outer::Block),
        (Display::TableCell, Outer::Block),
        (Display::None, Outer::Block),
        (Display::Inline, Outer::Inline),
        (Display::InlineBlock, Outer::Inline),
        (Display::InlineFlex, Outer::Inline),
    ] {
        assert_eq!(display.outer(), expected, "{display:?}");
    }
}

#[test]
fn inline_flex_is_a_flex_container_whose_outer_axis_is_inline() {
    // The whole point of the pair: the inner axis decides how children are laid out, the outer axis
    // decides how the box itself is sized and placed. `inline-flex` differs from `flex` on exactly
    // one of the two.
    assert!(Display::InlineFlex.is_flex_container());
    assert!(Display::Flex.is_flex_container());
    assert_eq!(Display::InlineFlex.outer(), Display::Inline.outer());
    assert_ne!(Display::InlineFlex.outer(), Display::Flex.outer());
    // And it is not a block that happens to be inline-level: the inner axes agree.
    assert_ne!(
        Display::InlineBlock.is_flex_container(),
        Display::InlineFlex.is_flex_container()
    );
}
