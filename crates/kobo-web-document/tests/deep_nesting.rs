//! A page may nest elements as deeply as its author, or a broken template,
//! likes. Fourteen kilobytes of opening tags used to end the app, because the
//! XML reader and the painter both call themselves once per level. A stack
//! overflow aborts the whole test program, so when one of these regresses the
//! run stops without naming it: run them one at a time to see which.

use kobo_web_document::{
    basic_page::paint_basic_column_families,
    box_tree::BoxTree,
    css_text_page::FontProvider,
    inline_lines::GlyphBitmap,
    parse_basic_style_tree, parse_document,
    style_diagnostics::{RefusalReason, RenderStatus},
    style_tree::StyleTree,
    Limits, MediaContext, SupplyBudget, Url,
};

/// Deepest element the page view accepts, counting `html` as zero.
const LIMIT: usize = 128;

struct Face;
impl FontProvider for Face {
    fn has_glyph(&self, c: char, _: bool) -> Option<bool> {
        Some(c.is_ascii())
    }
    fn advance(&self, _: char, size: u32, _: bool) -> Option<u32> {
        Some(size / 2)
    }
    fn line_height(&self, size: u32, _: bool) -> Option<u32> {
        Some(size + 4)
    }
    fn baseline_offset(&self, size: u32, _: bool) -> Option<i32> {
        i32::try_from(size).ok()
    }
    fn raster(&self, c: char, size: u32, _: bool) -> Option<GlyphBitmap> {
        c.is_ascii().then(|| GlyphBitmap {
            left: 0,
            top: -i32::try_from(size).unwrap(),
            width: size / 2,
            height: size,
            coverage: vec![255; (size * size / 2) as usize],
        })
    }
}

fn page_tree(html: &str) -> StyleTree {
    parse_basic_style_tree(
        html.as_bytes(),
        &[],
        &Limits::DEFAULT,
        MediaContext::new(536),
        SupplyBudget::CANONICAL,
        None,
    )
}

fn painted_commands(tree: &StyleTree) -> Result<usize, &'static str> {
    let boxes = BoxTree::from_style(tree);
    paint_basic_column_families(&boxes, 536, 30_000, &Face, &Face, &Face)
        .map(|(commands, _, _)| commands.len())
}

fn nested(open: &str, levels: usize, close: &str) -> String {
    format!(
        "<!doctype html><body>{}a{}",
        open.repeat(levels),
        close.repeat(levels)
    )
}

fn nested_xhtml(levels: usize) -> String {
    format!(
        "<?xml version=\"1.0\"?><html xmlns=\"http://www.w3.org/1999/xhtml\"><body>{}a{}</body></html>",
        "<i>".repeat(levels),
        "</i>".repeat(levels)
    )
}

fn assert_refused(html: &str) {
    let tree = page_tree(html);
    assert!(painted_commands(&tree).is_err());
    assert_eq!(tree.diagnostics.count(RefusalReason::DomNodes), 1);
    assert_eq!(tree.diagnostics.status(), RenderStatus::Incomplete);
    assert!(tree.truncated && tree.unsupported);
    assert!(tree.nodes.is_empty(), "nothing is left for a later walk");
}

#[test]
fn a_deeply_nested_xhtml_page_is_refused_rather_than_overflowing_the_xml_reader() {
    assert_refused(&nested_xhtml(2_000));
}

#[test]
fn deeply_nested_blocks_are_refused_rather_than_overflowing_the_painter() {
    assert_refused(&nested("<div>", 2_000, "</div>"));
}

#[test]
fn deeply_nested_tables_are_refused_rather_than_overflowing_the_painter() {
    assert_refused(&nested("<table><tr><td>", 500, "</td></tr></table>"));
}

#[test]
fn a_page_deep_enough_to_exhaust_any_stack_is_refused_before_it_is_styled() {
    // Matching selectors against every ancestor makes styling slower with the
    // square of the depth. Styling this page would run for minutes.
    assert_refused(&nested("<i>", 60_000, "</i>"));
}

#[test]
fn a_page_at_the_nesting_limit_still_paints_and_one_level_more_does_not() {
    // The painter's debug frames are several times larger than its release
    // ones. Give this test the eight megabytes the app has on the reader, not
    // the two a test thread gets.
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            // `html` is level zero, `body` one, and the text is one below the
            // innermost element. A parsed table adds its own `tbody`.
            for (open, close, levels_each) in [
                ("<div>", "</div>", 1),
                ("<div style='float:left'>", "</div>", 1),
                ("<div style='display:flex'>", "</div>", 1),
                ("<span style='display:inline-block'>", "</span>", 1),
                ("<ul><li>", "</li></ul>", 2),
                ("<table><tr><td>", "</td></tr></table>", 4),
            ] {
                let fits = (LIMIT - 2) / levels_each;
                let tree = page_tree(&nested(open, fits, close));
                assert!(!tree.truncated, "{open}");
                assert!(painted_commands(&tree).is_ok(), "{open}");
                assert_refused(&nested(open, fits + 1, close));
            }
            let tree = page_tree(&nested_xhtml(LIMIT - 2));
            assert!(!tree.truncated);
            assert!(painted_commands(&tree).is_ok());
            assert_refused(&nested_xhtml(LIMIT - 1));
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn reader_counts_the_links_of_a_deeply_nested_list_without_overflowing() {
    // Reader is where a refused page goes, so it has to survive the same page.
    let html = format!(
        "<!doctype html><body><ul><li>{}words{}</li></ul>",
        "<b>".repeat(60_000),
        "</b>".repeat(60_000)
    );
    let url = Url::parse("https://example.com/").unwrap();
    let document = parse_document(html.as_bytes(), &url, &Limits::DEFAULT);
    assert!(document.visible_text().contains("words"));
}
