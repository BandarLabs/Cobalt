//! Nested flex rows in the basic page painter (Sphinx/mobile-nav slice).
//!
//! A flex container whose child is itself a flex container keeps the row:
//! the nested child is measured by content, grows into a share with
//! `flex:auto`, and shrinkable measured items shrink to fit (CSS Flexbox 1
//! sec 9.7). Whitespace-only text children are anonymous flex items that
//! are not rendered (sec 4), so they neither disqualify the row nor take a
//! slot. Pure-inline inline children (a nav-logo link) blockify as items
//! measured by content. Only an unshrinkable nested row wider than its
//! container still stacks. No Chrome cross-check on this box: geometry is
//! pinned directly.
use kobo_web_document::{
    basic_page::{normalize_for_basic, paint_basic_page, PartialStats},
    box_tree::BoxTree,
    css_text_page::FontProvider,
    display_list::{Command, Rect, Rgb},
    inline_lines::GlyphBitmap,
    Limits, SupplyBudget,
};

struct Face;
impl FontProvider for Face {
    fn has_glyph(&self, c: char, _: bool) -> Option<bool> {
        Some(c.is_ascii())
    }
    fn advance(&self, _: char, s: u32, _: bool) -> Option<u32> {
        Some(s / 2)
    }
    fn line_height(&self, s: u32, _: bool) -> Option<u32> {
        Some(s + 4)
    }
    fn baseline_offset(&self, s: u32, _: bool) -> Option<i32> {
        i32::try_from(s).ok()
    }
    fn raster(&self, c: char, s: u32, _: bool) -> Option<GlyphBitmap> {
        c.is_ascii().then(|| GlyphBitmap {
            left: 0,
            top: -i32::try_from(s).unwrap(),
            width: s / 2,
            height: s,
            coverage: vec![255; (s * s / 2) as usize],
        })
    }
}

fn paint(body: &str) -> (Vec<Command>, PartialStats, i64) {
    let html = format!("<!doctype html><style>body{{margin:0}}</style>{body}");
    let bytes = normalize_for_basic(html.as_bytes(), 800);
    let styled = kobo_web_document::parse_style_tree_with_inline_sheets_and_selectors(
        &bytes,
        &[],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
    );
    paint_basic_page(&BoxTree::from_style(&styled), 800, 600, &Face).unwrap()
}

fn fills(commands: &[Command], color: u32) -> Vec<Rect> {
    let [_, r, g, b] = color.to_be_bytes();
    commands
        .iter()
        .filter_map(|command| match command {
            Command::Fill {
                rect,
                color: Rgb(cr, cg, cb),
                ..
            } if (*cr, *cg, *cb) == (r, g, b) => Some(*rect),
            _ => None,
        })
        .collect()
}

/// The Sphinx mobile-bar shape: an outer flex row whose items are a
/// fixed-width label and a nested flex wrapper holding a content-measured
/// logo block and a nested flex search form. Every item paints on the
/// same line, in order, instead of stacking.
#[test]
fn nested_rows_share_one_line() {
    let (commands, stats, _) = paint(
        r#"<div style="display:flex">
  <div style="display:flex;width:40px;height:40px;background:#111111"><span style="display:block;width:10px;height:10px;background:#555555"></span></div>
  <div style="display:flex;width:400px;height:40px;background:#eeeeee">
    <div style="background:#222222">logo</div>
    <form style="display:flex;width:100px;background:#333333"><span style="display:block;width:20px;height:20px;background:#444444"></span></form>
  </div>
</div>"#,
    );
    assert!(stats.skips.is_empty(), "{:?}", stats.skips);
    assert_eq!(
        stats.approximations.get("flex-as-block"),
        None,
        "{:?}",
        stats.approximations
    );
    assert_eq!(
        stats.approximations.get("flex-row-refused-nested-flex"),
        None,
        "{:?}",
        stats.approximations
    );
    assert!(
        stats
            .approximations
            .get("flex-row-basic")
            .copied()
            .unwrap_or(0)
            >= 3,
        "{:?}",
        stats.approximations
    );
    let label = fills(&commands, 0x0011_1111);
    let logo = fills(&commands, 0x0022_2222);
    let form = fills(&commands, 0x0033_3333);
    assert_eq!(label.len(), 1, "{label:?}");
    assert_eq!(logo.len(), 1, "{logo:?}");
    assert_eq!(form.len(), 1, "{form:?}");
    assert_eq!(
        (label[0].x, label[0].y),
        (0, 0),
        "the label starts the line"
    );
    assert_eq!(
        (logo[0].x, logo[0].y),
        (40, 0),
        "the logo slot follows the 40px label"
    );
    // What this case is about is that every item paints on ONE line, in order, with no gap and no
    // stacking, so the assertion is the invariant rather than a text-metric constant. Chrome 156 on
    // this exact fixture, body margin 0, 600 wide, default font: label 40x40 at 0, logo 28 wide at
    // 40, form 100 wide at 68. The engine places the form at 72 because its character-advance model
    // for "logo" is 4 x 8px + 8 slack = 32 where Times 16px measures 28. That 4px is the text model,
    // not the row: the old expectation of 80 (a 40px slot) was wrong about both.
    assert_eq!(form[0].y, 0, "the form is on the same line: {form:?}");
    assert_eq!(
        form[0].x,
        logo[0].x + i32::try_from(logo[0].width).unwrap(),
        "the form follows the logo slot with no gap: logo {logo:?} form {form:?}"
    );
}

/// Whitespace-only text children of a flex container are anonymous items
/// that are not rendered: they take no slot and do not stack the row.
#[test]
fn whitespace_children_take_no_slot() {
    let (commands, stats, _) = paint(
        "<div style=\"display:flex\">\n  <div style=\"width:100px;background:#9cf\"><div style=\"height:20px\"></div></div>\n  <div style=\"width:100px;background:#fc9\"><div style=\"height:20px\"></div></div>\n</div>",
    );
    assert_eq!(
        stats.approximations.get("flex-as-block"),
        None,
        "{:?}",
        stats.approximations
    );
    let a = fills(&commands, 0x0099_ccff);
    let b = fills(&commands, 0x00ff_cc99);
    assert_eq!(a.len(), 1, "{a:?}");
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!((a[0].x, a[0].y, a[0].width), (0, 0, 100));
    assert_eq!((b[0].x, b[0].y, b[0].width), (100, 0, 100));
}

/// A pure-inline inline child (a link) blockifies as a flex item measured
/// by content instead of disqualifying the row.
#[test]
fn pure_inline_child_measured_by_content() {
    let (commands, stats, _) = paint(
        "<div style=\"display:flex\"><a>Home</a><div style=\"width:80px;background:#fc9\"><div style=\"height:20px\"></div></div></div>",
    );
    assert_eq!(
        stats.approximations.get("flex-as-block"),
        None,
        "{:?}",
        stats.approximations
    );
    // This used to assert a `flex-row-natural-width` approximation, because the row could only
    // handle the inline child by estimating. It is measured by content now and needs no
    // approximation at all, so the counter is gone; the geometry below is what the case is about.
    assert_eq!(stats.approximations.get("flex-row-natural-width"), None);
    assert_eq!(stats.approximations.get("flex-row-basic"), Some(&1));
    // The sibling paints right after the inline child on the same line (stacked would be x=0,
    // y>=20). Chrome 156 on this fixture (tools/chrome-probe.mjs, 800 wide, body margin 0) puts the
    // `<a>` at 0 with width 39 and the 80px sibling at x=39; the engine puts it at 32, which is its
    // own text model for 4 characters at 8px each. The layout claim is the adjacency - the sibling
    // starts exactly where the inline child ends - and the difference is the text metric, not the
    // row. The old expectation of 40 was that same model plus a slack the row no longer adds.
    let b = fills(&commands, 0x00ff_cc99);
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!((b[0].x, b[0].y), (32, 0));
}

/// Measured items wider than the container shrink in proportion to base
/// size x flex-shrink instead of overflowing or stacking. The strict
/// all-block flex path declines this row (an inline item is present), so
/// the basic painter's own shrink pass does the work.
#[test]
fn shrinkable_items_shrink_to_fit() {
    let (_, stats, _) = paint(
        r#"<div style="display:flex;width:160px"><a>looooooooooooooong</a><div>alsoloooooooooooooooooong</div></div>"#,
    );
    assert_eq!(
        stats.approximations.get("flex-as-block"),
        None,
        "{:?}",
        stats.approximations
    );
    assert_eq!(
        stats.approximations.get("flex-row-shrunk"),
        Some(&1),
        "{:?}",
        stats.approximations
    );
    assert_eq!(stats.approximations.get("flex-row-basic"), Some(&1));
    assert_eq!(stats.approximations.get("flex-row-refused-overflow"), None);
}

/// flex-shrink:0 items never shrink; a row that still overflows falls back
/// to equal shares rather than painting past the border box.
#[test]
fn unshrinkable_items_keep_the_overflow_fallback() {
    let (_, stats, _) = paint(
        r#"<div style="display:flex;width:160px"><a style="flex-shrink:0">looooooooooooooong</a><div style="flex-shrink:0">alsoloooooooooooooooooong</div></div>"#,
    );
    assert_eq!(
        stats.approximations.get("flex-row-shrunk"),
        None,
        "{:?}",
        stats.approximations
    );
    assert_eq!(
        stats.approximations.get("flex-row-equal-fallback"),
        Some(&1),
        "{:?}",
        stats.approximations
    );
    assert_eq!(stats.approximations.get("flex-row-basic"), Some(&1));
}

/// An unshrinkable nested flex row wider than its container no longer stacks. It used to, on the
/// argument that painting it would spill past the border box; Chrome spills instead, and the panel
/// can paint past the edge too. Chrome 156 on this fixture at this width: the row is 120x20, the
/// unshrinkable item keeps its 356px content width at x=0, and the 50px sibling shrinks to nothing
/// and paints no fill at all.
#[test]
fn unshrinkable_nested_overflow_spills_like_chrome() {
    let long = "l".repeat(80); // 80 chars x 8px = 640px of content in a 120px row
    let (commands, stats, _) = paint(&format!(
        "<div style=\"display:flex;width:120px;background:#ccc\"><div style=\"display:flex;flex-shrink:0;background:#111\"><span>{long}</span></div><div style=\"width:50px;background:#eee\"><div style=\"height:20px\"></div></div></div>"
    ));
    assert_eq!(
        stats.approximations.get("flex-row-refused-nested-flex"),
        None,
        "the row lays out now: {:?}",
        stats.approximations
    );
    assert_eq!(
        stats.approximations.get("flex-row-overflow-nested-flex"),
        Some(&1),
        "the spill is counted, not silent: {:?}",
        stats.approximations
    );
    assert_eq!(
        stats.approximations.get("flex-as-block"),
        None,
        "nothing stacks: {:?}",
        stats.approximations
    );
    let item = fills(&commands, 0x0011_1111);
    assert_eq!(item.len(), 1, "{item:?}");
    assert_eq!((item[0].x, item[0].y), (0, 0));
    assert!(
        item[0].width > 120,
        "the unshrinkable item keeps its content width past the container: {item:?}"
    );
    let sibling = fills(&commands, 0x00ee_eeee);
    assert!(
        sibling.is_empty(),
        "the 50px sibling shrinks to nothing, as Chrome paints it: {sibling:?}"
    );
}

/// An empty element whose only paint is a background (the Sphinx
/// hamburger span, `background:currentColor`) is a visible flex item: it
/// takes a slot and its background paints, instead of the row falling
/// back to a block stack where the item vanishes. A textless share child
/// does not trip the 64px narrow-column refusal, which guards readable
/// text only.
#[test]
fn decorated_empty_item_paints() {
    let (commands, stats, _) = paint(
        r#"<label style="width:40px;display:flex;padding:8px;color:#112233"><span style="height:2px;width:100%;background:currentColor"></span></label>"#,
    );
    assert_eq!(
        stats.approximations.get("flex-as-block"),
        None,
        "{:?}",
        stats.approximations
    );
    assert_eq!(
        stats.approximations.get("flex-row-refused-narrow"),
        None,
        "{:?}",
        stats.approximations
    );
    let bar = fills(&commands, 0x0011_2233);
    assert_eq!(bar.len(), 1, "{bar:?}");
    assert_eq!(bar[0].height, 2, "{bar:?}");
    assert!(bar[0].width > 0, "{bar:?}");
}

/// A growing pure-inline child (`flex:1`, like mdBook's .menu-title)
/// takes a share of the leftover row width instead of a content-measured
/// fixed slot, so its text-align:center centres across the row.
#[test]
fn growing_inline_child_takes_share() {
    let (commands, stats, _) = paint(
        r#"<div style="display:flex"><div style="width:100px;background:#9cf"><div style="height:20px"></div></div><h1 style="flex:1;text-align:center;font-size:16px;margin:0">Title</h1></div>"#,
    );
    // The growing inline item is handled exactly now, so the `flex-row-inline-grow` approximation
    // this case used to require is gone and asserting it would be asserting a crutch that is not
    // there any more.
    assert_eq!(
        stats.approximations.get("flex-row-inline-grow"),
        None,
        "{:?}",
        stats.approximations
    );
    // Chrome 156 on this fixture at this test's own width (tools/chrome-probe.mjs, 800 wide, body
    // margin 0): the h1 takes flex:1 from x=100 to x=800, a 700px share, and its centred 16px "Title"
    // starts around x=431. The engine starts at 430. The bound below accepts that and rejects the
    // answer this case exists to rule out: a content-width slot, which would put the run near x=100.
    let run_start = commands
        .iter()
        .filter_map(|command| match command {
            Command::GlyphRun { layout, .. } => Some(layout.x),
            _ => None,
        })
        .min()
        .expect("a glyph run");
    assert!(
        (400..=460).contains(&run_start),
        "run starts at {run_start}, expected the centre of a 700px share (Chrome: 431)"
    );
}

/// align-items:stretch (the initial value): an auto-height item with a
/// background paints that background across the full row height; an item
/// with a definite px height keeps its own size. Borders are not
/// stretched (disclosed approximation).
#[test]
fn stretch_extends_item_backgrounds() {
    let (commands, stats, _) = paint(
        r#"<div style="display:flex"><div style="width:60px;height:40px;background:#123456"></div><div style="width:60px;background:#abcdef"><span style="display:block;height:10px"></span></div><div style="width:60px;height:20px;background:#fedcba"></div></div>"#,
    );
    assert_eq!(
        stats.approximations.get("flex-row-stretch-height"),
        Some(&1),
        "{:?}",
        stats.approximations
    );
    let stretched = fills(&commands, 0x00ab_cdef);
    assert_eq!(stretched.len(), 1, "{stretched:?}");
    assert_eq!(stretched[0].height, 40, "{stretched:?}");
    let definite = fills(&commands, 0x00fe_dcba);
    assert_eq!(definite.len(), 1, "{definite:?}");
    assert_eq!(definite[0].height, 20, "{definite:?}");
}

/// align-items:center shifts an item down by half the row slack instead
/// of top-aligning it.
#[test]
fn center_shifts_items_vertically() {
    let (commands, stats, _) = paint(
        r#"<div style="display:flex;align-items:center"><div style="width:60px;height:40px;background:#123456"></div><div style="width:60px;background:#abcdef"><span style="display:block;height:10px"></span></div></div>"#,
    );
    assert_eq!(
        stats.approximations.get("flex-row-item-centered"),
        Some(&1),
        "{:?}",
        stats.approximations
    );
    let centered = fills(&commands, 0x00ab_cdef);
    assert_eq!(centered.len(), 1, "{centered:?}");
    assert_eq!(centered[0].y, 15, "{centered:?}");
}

/// Alignment measurement stays bounded at any nesting depth: each box
/// is measured at most once per width (cache) and rows deeper than
/// `MAX_FLEX_MEASURE_DEPTH` skip measurement entirely (counted), so
/// depth-12 nesting neither truncates the page nor multiplies work.
#[test]
fn deeply_nested_rows_stay_bounded() {
    let depth = 12;
    let mut html = String::new();
    for _ in 0..depth {
        html.push_str("<div style=\"display:flex;align-items:center\">");
    }
    html.push_str("<div style=\"width:10px;height:10px;background:#112233\"></div>");
    for _ in 0..depth {
        html.push_str("</div>");
    }
    let (commands, stats, _) = paint(&html);
    assert!(!stats.output_truncated, "{:?}", stats.approximations);
    // Levels 0..8 measure; levels 8..12 skip, one skip per row.
    assert_eq!(
        stats.approximations.get("flex-row-measure-depth-skipped"),
        Some(&4),
        "{:?}",
        stats.approximations
    );
    let bar = fills(&commands, 0x0011_2233);
    assert_eq!(bar.len(), 1, "{bar:?}");
    assert_eq!((bar[0].width, bar[0].height), (10, 10), "{bar:?}");
}

#[test]
fn flex_gaps_separate_links_and_leave_room_for_growing_items() {
    let (commands, stats, _) = paint(
        r#"<nav style="display:flex;gap:12px">
        <div style="flex-grow:1;background:#111111">Title</div>
        <a href="/one" style="background:#222222">Read</a>
        <a href="/two" style="background:#333333">Find</a>
    </nav>"#,
    );
    assert!(stats.skips.is_empty());
    let [a, b, c] = [0x11_11_11, 0x22_22_22, 0x33_33_33].map(|color| fills(&commands, color)[0]);
    let right = |r: Rect| r.x + i32::try_from(r.width).unwrap();
    assert_eq!(b.x - right(a), 12);
    assert_eq!(c.x - right(b), 12);
    assert_eq!(right(c), 800);
}

#[test]
fn unresolved_inline_padding_is_not_a_pixel_count() {
    let (commands, _, _) =
        paint("<p>Read <code style='background:#123456;padding:0 2%'>name</code> here</p>");
    let chips = fills(&commands, 0x12_34_56);
    assert_eq!(chips.len(), 1);
    assert!(chips[0].width < 100);
}
