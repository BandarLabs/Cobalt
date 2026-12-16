//! CSS `background-image` through the BASIC page painter: what is parsed,
//! what is painted in which order, and the pixels a supplied bitmap makes.
use std::collections::BTreeMap;

use kobo_web_document::{
    basic_page::{normalize_for_basic, paint_basic_page},
    bg_image::{self, Bitmap, Dim, Pos, Size},
    bg_requests,
    box_tree::BoxTree,
    css_text_page::FontProvider,
    display_list::{Command, DisplayList, Rgb},
    inline_lines::GlyphBitmap,
    style_tree::StyleTree,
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

fn page(body: &str) -> (StyleTree, Vec<Command>) {
    let html = format!("<!doctype html><style>body{{margin:0}}</style>{body}");
    let bytes = normalize_for_basic(html.as_bytes(), 800);
    let styled = kobo_web_document::parse_style_tree_with_inline_sheets_and_selectors(
        &bytes,
        &[],
        &Limits::DEFAULT,
        None,
        SupplyBudget::CANONICAL,
    );
    let (commands, _stats, _height) =
        paint_basic_page(&BoxTree::from_style(&styled), 200, 200, &Face).unwrap();
    (styled, commands)
}

fn images(commands: &[Command]) -> usize {
    commands
        .iter()
        .filter(|c| matches!(c, Command::BgImage { .. }))
        .count()
}

#[test]
fn a_url_background_paints_one_image_command_with_authored_case_and_placement() {
    let (tree, commands) = page(
        "<div style=\"width:100px;height:40px;background-image:url('Img/Pic.PNG');\
         background-size:20px 10px;background-position:right top;background-repeat:no-repeat\"></div>",
    );
    assert_eq!(images(&commands), 1);
    let requests = bg_requests::requests(&tree, &commands);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].url, "Img/Pic.PNG");
    assert_eq!(requests[0].area, (100, 40));
    let spec = requests[0].spec;
    assert_eq!(spec.size, Size::Explicit(Dim::Px(20), Dim::Px(10)));
    assert_eq!((spec.x, spec.y), (Pos::Percent(100), Pos::Percent(0)));
    assert!(!spec.repeat_x && !spec.repeat_y);
    assert_eq!(bg_requests::sources(&tree), vec!["Img/Pic.PNG"]);
    assert_eq!(requests[0].tile((40, 20)), Some((20, 10)));
}

#[test]
fn the_image_sits_above_the_box_colour_and_below_its_text() {
    let (_tree, commands) =
        page("<div style=\"width:100px;background:#00ff00;background-image:url(a.png)\">hi</div>");
    let fill = commands
        .iter()
        .position(|c| {
            matches!(
                c,
                Command::Fill {
                    color: Rgb(0, 255, 0),
                    ..
                }
            )
        })
        .expect("the colour fill");
    let image = commands
        .iter()
        .position(|c| matches!(c, Command::BgImage { .. }))
        .expect("the image");
    let glyph = commands
        .iter()
        .position(|c| matches!(c, Command::GlyphRun { .. }))
        .expect("text");
    assert!(fill < image && image < glyph, "{fill} {image} {glyph}");
}

#[test]
fn data_urls_keep_their_commas_and_case() {
    let (tree, commands) = page(
        "<div style=\"height:10px;background-image:url(data:image/svg+xml;base64,PHN2Zz4=,AbC)\"></div>",
    );
    assert_eq!(images(&commands), 1);
    assert_eq!(
        bg_requests::sources(&tree),
        vec!["data:image/svg+xml;base64,PHN2Zz4=,AbC"]
    );
}

#[test]
fn a_later_background_shorthand_resets_the_image_and_none_clears_it() {
    let (_t, commands) = page(
        "<div style=\"height:10px;background-image:url(a.png);background:red\"></div>\
         <div style=\"height:10px;background-image:url(a.png);background-image:none\"></div>",
    );
    assert_eq!(images(&commands), 0);
}

#[test]
fn unsupported_image_values_still_paint_no_image() {
    for value in [
        "linear-gradient(red, blue)",
        "url(a.png), url(b.png)",
        "image-set(url(a.png) 1x)",
        "url(a\\\\b.png)",
    ] {
        let (tree, commands) = page(&format!(
            "<div style=\"height:10px;background-image:{value}\"></div>"
        ));
        assert_eq!(images(&commands), 0, "{value}");
        assert!(bg_requests::sources(&tree).is_empty(), "{value}");
    }
}

#[test]
fn position_and_repeat_forms_parse_like_css() {
    let spec_of = |declarations: &str| {
        let (tree, commands) = page(&format!(
            "<div style=\"height:10px;background-image:url(a.png);{declarations}\"></div>"
        ));
        bg_requests::requests(&tree, &commands)[0].spec
    };
    let s = spec_of("background-position:center");
    assert_eq!((s.x, s.y), (Pos::Percent(50), Pos::Percent(50)));
    let s = spec_of("background-position:bottom");
    assert_eq!((s.x, s.y), (Pos::Percent(50), Pos::Percent(100)));
    let s = spec_of("background-position:bottom right");
    assert_eq!((s.x, s.y), (Pos::Percent(100), Pos::Percent(100)));
    let s = spec_of("background-position:10px 25%");
    assert_eq!((s.x, s.y), (Pos::Px(10), Pos::Percent(25)));
    let s = spec_of("background-repeat:repeat-x");
    assert!(s.repeat_x && !s.repeat_y);
    let s = spec_of("background-repeat:no-repeat repeat");
    assert!(!s.repeat_x && s.repeat_y);
    let s = spec_of("background-size:cover");
    assert_eq!(s.size, Size::Cover);
    let s = spec_of("background-size:50%");
    assert_eq!(s.size, Size::Explicit(Dim::Percent(50), Dim::Auto));
    // An invalid value is dropped and leaves the initial one.
    let s = spec_of("background-size:12em;background-repeat:sideways");
    assert_eq!(s, bg_image::Spec::INITIAL);
}

fn rebuild(commands: &[Command]) -> DisplayList {
    let mut list = DisplayList::default();
    for command in commands {
        match command {
            Command::Fill {
                rect,
                color,
                source,
            } => list.fill(*rect, *color, *source).unwrap(),
            Command::BgImage { area, spec, source } => {
                list.bg_image(*area, *spec, *source).unwrap();
            }
            _ => {}
        }
    }
    list
}

#[test]
fn a_supplied_bitmap_paints_pixels_and_without_one_the_page_is_unchanged() {
    let (tree, commands) = page(
        "<div style=\"width:60px;height:40px;background:#0000ff;background-image:url(a.png);\
         background-size:20px 20px;background-repeat:no-repeat;background-position:right bottom\"></div>",
    );
    let list = rebuild(&commands);
    let plain = list.rasterize(200, 100, Rgb(255, 255, 255)).unwrap();
    let request = &bg_requests::requests(&tree, &commands)[0];
    let red = Bitmap {
        width: 2,
        height: 2,
        rgba: [255, 0, 0, 255].repeat(4),
    };
    let mut bitmaps = BTreeMap::new();
    bitmaps.insert(request.node, red);
    let painted = list
        .rasterize_with_bitmaps(200, 100, Rgb(255, 255, 255), &bitmaps)
        .unwrap();
    let at = |buf: &[u8], x: usize, y: usize| {
        let i = (y * 200 + x) * 4;
        [buf[i], buf[i + 1], buf[i + 2]]
    };
    // Box is x 0..60, y 0..40. The tile is 20x20 at the bottom right.
    assert_eq!(at(&plain, 50, 30), [0, 0, 255]);
    assert_eq!(at(&painted, 50, 30), [255, 0, 0]);
    assert_eq!(at(&painted, 59, 39), [255, 0, 0]);
    assert_eq!(at(&painted, 39, 30), [0, 0, 255], "left of the tile");
    assert_eq!(at(&painted, 50, 19), [0, 0, 255], "above the tile");
    assert_eq!(at(&painted, 61, 30), [255, 255, 255], "outside the box");
    // An empty map is the old rasterize.
    assert_eq!(
        list.rasterize_with_bitmaps(200, 100, Rgb(255, 255, 255), &BTreeMap::new())
            .unwrap(),
        plain
    );
}

fn shorthand_decor(style: &str) -> (Option<kobo_web_document::style_tree::StyleTree>, bool) {
    let html = format!("<!doctype html><p style='{style}'>ab</p>");
    let tree = kobo_web_document::parse_style_tree(html.as_bytes(), &[], &Limits::DEFAULT);
    let unsupported = tree.unsupported;
    (Some(tree), unsupported)
}

#[test]
fn shorthand_one_layer_sets_image_repeat_position_size_and_colour() {
    let (tree, bad) =
        shorthand_decor("background:#ff0000 URL(Img/A.png) no-repeat 10px 20px/8px 4px");
    let tree = tree.unwrap();
    assert!(!bad);
    assert_eq!(tree.bg_urls, vec!["Img/A.png".to_owned()]);
    let p = tree.nodes.iter().find(|n| n.tag == "p").unwrap();
    assert_eq!(p.style.background_color, Some(0xff_00_00));
    assert_ne!(p.style.decor.image, 0);
    let spec = p.style.decor.bg;
    assert_eq!((spec.repeat_x, spec.repeat_y), (false, false));
    assert_eq!((spec.x, spec.y), (Pos::Px(10), Pos::Px(20)));
    assert_eq!(spec.size, Size::Explicit(Dim::Px(8), Dim::Px(4)));
}

#[test]
fn shorthand_defaults_slash_forms_and_data_urls() {
    let (tree, bad) =
        shorthand_decor("background:url(data:image/svg+xml;base64,AB/C=) center/cover");
    let tree = tree.unwrap();
    assert!(!bad);
    assert_eq!(
        tree.bg_urls,
        vec!["data:image/svg+xml;base64,AB/C=".to_owned()]
    );
    let p = tree.nodes.iter().find(|n| n.tag == "p").unwrap();
    assert_eq!(p.style.decor.bg.size, Size::Cover);
    assert_eq!(
        (p.style.decor.bg.x, p.style.decor.bg.y),
        (Pos::Percent(50), Pos::Percent(50))
    );
    assert!(p.style.decor.bg.repeat_x && p.style.decor.bg.repeat_y);
    // image alone; a later shorthand without it resets everything
    let (tree, bad) = shorthand_decor("background:url(a.png);background:red");
    let tree = tree.unwrap();
    assert!(!bad);
    let p = tree.nodes.iter().find(|n| n.tag == "p").unwrap();
    assert_eq!(p.style.decor.image, 0);
    assert_eq!(p.style.background_color, Some(0xff_00_00));
}

#[test]
fn shorthand_refuses_multi_layer_gradient_and_unmodelled_parts() {
    // Genuinely unmodelled shorthand parts still refuse the page: several layers, a gradient layer
    // beside a url, fixed attachment, a padding-box origin, and any part the grammar does not know.
    for style in [
        "background:url(a.png),url(b.png)",
        "background:url(a.png),red",
        "background:linear-gradient(red,blue) url(a.png)",
        "background:url(a.png) fixed",
        "background:url(a.png) padding-box",
        "background:url(a.png) red blue",
        "background:url(a.png) 1px 2px 3px",
        "background:url(a.png) no-repeat repeat-x",
        "background:url(a.png)/cover",
    ] {
        let (_, bad) = shorthand_decor(style);
        assert!(bad, "{style}");
    }
}

/// Moved out of the list above, deliberately, with its reason. `var(--x)` with no definition and
/// no fallback is a substitution failure, which CSS Custom Properties Level 1 makes invalid at
/// computed-value time: the shorthand's longhands take their initial values and the page still
/// renders. It is the same distinction as the custom-property cycle change: one declaration is
/// wrong, not the page. The refusal that remains is that nothing from a declaration which did not
/// resolve may be adopted, so no image is fetched and no colour is painted.
#[test]
fn unresolvable_var_in_a_shorthand_is_invalid_at_computed_value_time_not_a_page_refusal() {
    let (tree, bad) = shorthand_decor("background:var(--x) url(a.png)");
    assert!(!bad, "one unresolved var must not refuse the page");
    let tree = tree.unwrap();
    assert!(
        tree.bg_urls.is_empty(),
        "no url from an unresolved declaration: {:?}",
        tree.bg_urls
    );
    let p = node_p(&tree);
    assert_eq!(p.style.decor.image, 0);
    assert_eq!(p.style.background_color, None);
}

fn node_p(
    tree: &kobo_web_document::style_tree::StyleTree,
) -> &kobo_web_document::style_tree::StyledNode {
    tree.nodes.iter().find(|n| n.tag == "p").unwrap()
}

#[test]
fn url_plus_transparent_gradient_layers_paint_only_the_url() {
    for style in [
        "background-image:url(\"triangle.svg\"), linear-gradient(transparent, transparent)",
        "background-image:linear-gradient(to bottom, rgba(0,0,0,0) 0%, transparent 100%), url(triangle.svg)",
        "background-image:url(triangle.svg),linear-gradient(180deg,rgba(255 255 255 / 0),rgb(1 2 3 / 0%)),none",
    ] {
        let (tree, bad) = shorthand_decor(&style.replace('"', ""));
        let tree = tree.unwrap();
        assert!(!bad, "{style}");
        assert_eq!(tree.bg_urls, vec!["triangle.svg".to_owned()], "{style}");
        assert_ne!(node_p(&tree).style.decor.image, 0, "{style}");
    }
}

#[test]
fn shorthand_url_plus_transparent_gradient_layers() {
    let (tree, bad) = shorthand_decor(
        "background:url(a.svg) no-repeat 2px 3px/10px 12px, linear-gradient(transparent, transparent) #00f",
    );
    let tree = tree.unwrap();
    assert!(!bad);
    let p = node_p(&tree);
    assert_eq!(p.style.background_color, Some(0x00_00_ff));
    let spec = p.style.decor.bg;
    assert_eq!((spec.repeat_x, spec.repeat_y), (false, false));
    assert_eq!((spec.x, spec.y), (Pos::Px(2), Pos::Px(3)));
    assert_eq!(spec.size, Size::Explicit(Dim::Px(10), Dim::Px(12)));
    let (tree, bad) = shorthand_decor(
        "background:linear-gradient(transparent,transparent) repeat-x, url(b.svg) center",
    );
    assert!(!bad);
    assert_ne!(node_p(&tree.unwrap()).style.decor.image, 0);
}

#[test]
fn only_provably_transparent_extra_layers_are_accepted() {
    for style in [
        "background-image:url(a.svg),url(b.svg)",
        "background-image:url(a.svg),linear-gradient(red,transparent)",
        "background-image:url(a.svg),linear-gradient(transparent,rgba(0,0,0,0.5))",
        "background-image:url(a.svg),linear-gradient(transparent)",
        "background-image:url(a.svg),radial-gradient(transparent,transparent)",
        "background-image:url(a.svg),linear-gradient(transparent,var(--c))",
        "background-image:linear-gradient(transparent,transparent)",
        "background-image:url(a.svg),image-set(url(b.png) 1x)",
        "background:url(a.svg),linear-gradient(red,blue)",
        "background:url(a.svg) #fff,linear-gradient(transparent,transparent)",
        "background:url(a.svg),url(b.svg)",
        "background:url(a.svg),linear-gradient(transparent,transparent) fixed",
        "background:url(a.svg),red",
    ] {
        let (_, bad) = shorthand_decor(style);
        assert!(bad, "{style}");
    }
}

#[test]
fn per_layer_size_position_repeat_lists_apply_only_when_unambiguous() {
    let ok = "background-image:url(a.svg),linear-gradient(transparent,transparent);background-size:10px 10px, 10px 10px;background-repeat:no-repeat,no-repeat;background-position:1px 1px,1px 1px";
    let (tree, bad) = shorthand_decor(ok);
    let tree = tree.unwrap();
    assert!(!bad);
    let spec = node_p(&tree).style.decor.bg;
    assert_eq!(spec.size, Size::Explicit(Dim::Px(10), Dim::Px(10)));
    assert!(!spec.repeat_x);
    for style in [
        "background-size:10px,20px",
        "background-repeat:no-repeat,repeat",
        "background-position:1px 1px,2px 2px",
    ] {
        let (_, bad) = shorthand_decor(style);
        assert!(bad, "{style}");
    }
}

#[test]
fn url_with_transparent_gradient_layer_paints_exactly_one_image() {
    for value in [
        "url(a.png), linear-gradient(transparent, transparent)",
        "url(a.png), none",
    ] {
        let (tree, commands) = page(&format!(
            "<div style=\"height:10px;background-image:{value}\"></div>"
        ));
        assert_eq!(images(&commands), 1, "{value}");
        assert_eq!(bg_requests::sources(&tree), vec!["a.png"], "{value}");
    }
}
