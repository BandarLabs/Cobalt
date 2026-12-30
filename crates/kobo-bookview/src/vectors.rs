//! Static plots exported from PDF. The viewport is enough for pagination.
//! Parse paths and rasterize only when the page is near.
use kobo_image::Picture;
use resvg::{tiny_skia, usvg};

const MAX_BYTES: usize = 12 * 1024 * 1024;

fn header(bytes: &[u8]) -> Option<&str> {
    if bytes.len() > MAX_BYTES {
        return None;
    }
    if !bytes.starts_with(b"<svg") && !bytes.starts_with(b"<?xml") {
        return None;
    }
    let head = bytes.get(..bytes.len().min(4096))?;
    let start = head.windows(4).position(|w| w == b"<svg")?;
    let head = head.get(start..)?;
    let end = head.iter().position(|&b| b == b'>')?;
    std::str::from_utf8(&head[..end]).ok()
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the ratio is finite and clamped to a 4096 pixel box"
)]
pub(super) fn dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let tag = header(bytes)?;
    let (width, height) = if let Some(view) = kobo_html::attribute(tag, "viewbox") {
        let mut parts = view
            .split(|c: char| c.is_ascii_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .skip(2);
        (
            parts.next()?.parse::<f64>().ok()?,
            parts.next()?.parse::<f64>().ok()?,
        )
    } else {
        let side = |key| {
            kobo_html::attribute(tag, key)?
                .trim_end_matches(|c: char| c.is_ascii_alphabetic())
                .parse::<f64>()
                .ok()
        };
        (side("width")?, side("height")?)
    };
    if !width.is_finite() || !height.is_finite() || width <= 0. || height <= 0. {
        return None;
    }
    let side = |n: f64| (4096. * (n / width.max(height))).round().clamp(1., 4096.) as u32;
    Some((side(width), side(height)))
}

// A fixed page may position every glyph. A substitute with wider letters
// overprints its neighbours. Keep publisher aliases local to this drawing.
fn page_fonts(
    document: Option<&kobo_doc::Document>,
    svg: &str,
) -> std::sync::Arc<usvg::fontdb::Database> {
    use std::sync::Arc;
    use usvg::fontdb::{Source, Style, Weight};
    let mut db = super::diagrams::fonts();
    // Phonetic Extensions include the literal small capitals used in
    // some fixed editions, even when the embedded face lacks them.
    if svg
        .chars()
        .any(|c| matches!(c, '\u{250}'..='\u{2af}' | '\u{1d00}'..='\u{1dbf}'))
    {
        use kobo_faces::packed;
        if let Some(text) = packed::open(packed::TEXT) {
            Arc::make_mut(&mut db).load_font_data(text.to_vec());
        }
    }
    let Some(doc) = document.filter(|d| d.is_epub && svg.contains("font-family")) else {
        return db;
    };
    for font in doc.fonts.values().take(32) {
        let Some(family) = font
            .family
            .as_ref()
            .filter(|name| svg.contains(name.as_str()))
        else {
            continue;
        };
        if !(font.bytes.starts_with(b"OTTO") || font.bytes.starts_with(&[0, 1, 0, 0])) {
            continue;
        }
        let local = Arc::make_mut(&mut db);
        for id in local.load_font_source(Source::Binary(Arc::new(font.bytes.clone()))) {
            let Some(mut face) = local.face(id).cloned() else {
                continue;
            };
            local.remove_face(id);
            face.families = vec![(family.clone(), usvg::fontdb::Language::English_UnitedStates)];
            face.weight = if font.bold {
                Weight::BOLD
            } else {
                Weight::NORMAL
            };
            face.style = if font.italic {
                Style::Italic
            } else {
                Style::Normal
            };
            local.push_face_info(face);
        }
    }
    db
}

#[allow(clippy::cast_precision_loss, reason = "the raster fits the panel")]
pub(super) fn draw_with_fonts(
    bytes: &[u8],
    fit: (u32, u32),
    document: Option<&kobo_doc::Document>,
) -> Option<Picture> {
    dimensions(bytes)?;
    let svg = std::str::from_utf8(bytes).ok()?;
    let doc = kobo_svg::parse(svg, 100_000).ok()?;
    if !doc.root_element().has_tag_name("svg") {
        return None;
    }
    // PDF converters reuse paths for glyphs. Only allow local references to
    // leaf graphics or groups without nested instances. Otherwise a few
    // nested references could multiply a small file enormously.
    let paths: std::collections::BTreeMap<_, _> = doc
        .descendants()
        .filter_map(|node| {
            let id = node.attribute("id")?;
            match node.tag_name().name() {
                "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon"
                | "image" => {}
                "g" if !node.descendants().any(|n| n.has_tag_name("use")) => {}
                _ => return None,
            }
            Some((id, node.range().len()))
        })
        .collect();
    let mut expanded = 0_usize;
    for node in doc.descendants().filter(usvg::roxmltree::Node::is_element) {
        let name = node.tag_name().name();
        if node.ancestors().take(65).count() > 64
            || matches!(
                name,
                "filter" | "pattern" | "foreignObject" | "script" | "style"
            )
        {
            return None;
        }
        if name == "use" {
            let id = node
                .attributes()
                .find(|a| a.name() == "href")?
                .value()
                .strip_prefix('#')?;
            expanded = expanded.checked_add(*paths.get(id)?)?;
            if expanded > 32 * 1024 * 1024 {
                return None;
            }
        }
    }
    let area = std::sync::atomic::AtomicU64::new(0);
    let bitmap = |data: std::sync::Arc<Vec<u8>>| {
        let (w, h) = kobo_image::size(&data).ok()?;
        let pixels = u64::from(w) * u64::from(h);
        if area.fetch_add(pixels, std::sync::atomic::Ordering::Relaxed) + pixels
            > kobo_image::MAX_PIXELS
        {
            return None;
        }
        if data.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(usvg::ImageKind::PNG(data))
        } else if data.starts_with(&[255, 216]) {
            Some(usvg::ImageKind::JPEG(data))
        } else {
            None
        }
    };
    let options = usvg::Options {
        fontdb: page_fonts(document, svg),
        font_family: "Literata".into(),
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_string: Box::new(|name, _| {
                // No filesystem or network fallback, even for nested SVG.
                bitmap(document?.plate_art.get(name)?.clone())
            }),
            resolve_data: Box::new(|_, data, _| bitmap(data)),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_xmltree(&doc, &options).ok()?;
    let size = tree.size();
    if tree.root().children().is_empty() || fit.0.max(fit.1) > 4096 {
        return None;
    }
    let mut pix = tiny_skia::Pixmap::new(fit.0, fit.1)?;
    pix.fill(tiny_skia::Color::WHITE);
    let transform =
        tiny_skia::Transform::from_scale(fit.0 as f32 / size.width(), fit.1 as f32 / size.height());
    resvg::render(&tree, transform, &mut pix.as_mut());
    let rgb = pix
        .data()
        .chunks_exact(4)
        .flat_map(|p| p[..3].iter().copied())
        .collect();
    Picture::from_rgb(fit.0, fit.1, rgb).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    fn draw(bytes: &[u8], fit: (u32, u32)) -> Option<Picture> {
        draw_with_fonts(bytes, fit, None)
    }

    #[test]
    fn a_publisher_family_is_only_available_in_its_own_drawing() {
        let mut doc = kobo_doc::Document {
            is_epub: true,
            ..Default::default()
        };
        doc.fonts.insert(
            "type.ttf".into(),
            kobo_doc::EmbeddedFont {
                family: Some("Plate Serif".into()),
                bytes: kobo_text::SERIF_FONT.to_vec(),
                bold: false,
                italic: false,
                media_type: "font/ttf".into(),
            },
        );
        let svg = r#"<text style="font-family:Plate Serif">ᴀᴛʟᴀꜱ</text>"#;
        let local = page_fonts(Some(&doc), svg);
        let has = |db: &usvg::fontdb::Database, name: &str| {
            db.faces()
                .any(|f| f.families.iter().any(|(family, _)| family == name))
        };
        assert!(has(&local, "Plate Serif"));
        assert!(has(&local, "Cobalt Text"));
        assert!(!has(&page_fonts(None, svg), "Plate Serif"));
    }

    #[test]
    fn plot_uses_the_viewport_and_only_local_glyphs() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 100 50"><defs><path id="a" d="M0 0H100V50H0Z"/></defs><use xlink:href="#a"/></svg>"##;
        assert_eq!(dimensions(svg), Some((4096, 2048)));
        let pixels = draw(svg, (300, 150)).unwrap().into_grey();
        assert_eq!(pixels.len(), 45000);
        assert!(pixels.iter().all(|&g| g == 0));
        let grouped = std::str::from_utf8(svg)
            .unwrap()
            .replace(r#"<path id="a""#, r#"<g id="a"><path"#)
            .replace("</defs>", "</g></defs>");
        assert!(draw(grouped.as_bytes(), (300, 150)).is_some());
        let nested = grouped.replace("</g>", r##"<use xlink:href="#a"/></g>"##);
        assert!(draw(nested.as_bytes(), (300, 150)).is_none());
        for target in ["file:///a", "https://example.org/b.svg", "#missing"] {
            let xml = std::str::from_utf8(svg).unwrap().replace("#a", target);
            assert!(draw(xml.as_bytes(), (300, 150)).is_none());
        }
        assert!(draw(
            br#"<svg viewBox="0 0 100 50"><filter id="x"/></svg>"#,
            (200, 100)
        )
        .is_none());
    }

    /// A picture in a book that refers to itself once ended the whole app.
    fn refused(svg: &str) {
        assert!(draw(svg.as_bytes(), (90, 90)).is_none());
    }

    #[test]
    fn three_masks_that_use_each_other_are_not_drawn() {
        refused(include_str!("../../kobo-svg/drawings/three-masks.svg"));
    }

    #[test]
    fn three_clip_paths_that_use_each_other_are_not_drawn() {
        refused(include_str!("../../kobo-svg/drawings/three-clip-paths.svg"));
    }

    #[test]
    fn a_pattern_inside_the_shape_it_fills_is_not_drawn() {
        refused(include_str!(
            "../../kobo-svg/drawings/pattern-in-its-own-fill.svg"
        ));
    }

    #[test]
    fn a_clip_path_and_a_mask_that_use_each_other_are_not_drawn() {
        refused(include_str!(
            "../../kobo-svg/drawings/clip-path-and-mask.svg"
        ));
    }

    #[test]
    fn a_ring_through_a_clip_path_a_mask_and_a_pattern_is_not_drawn() {
        refused(include_str!(
            "../../kobo-svg/drawings/clip-path-mask-and-pattern.svg"
        ));
    }

    #[test]
    fn nine_thousand_nested_groups_are_not_drawn() {
        refused(&format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 9 9">{}<rect width="9" height="9"/>{}</svg>"#,
            "<g>".repeat(9000),
            "</g>".repeat(9000)
        ));
    }

    #[test]
    fn a_long_chain_of_masks_that_never_closes_is_not_drawn() {
        let mut chain = String::new();
        for at in 0..500 {
            let next = at + 1;
            write!(
                chain,
                r#"<mask id="{at}"><path d="M0 0h9v9z" mask="url(#{next})"/></mask>"#
            )
            .unwrap();
        }
        refused(&format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 9 9">{chain}<mask id="500"><path d="M0 0h9v9z"/></mask><rect width="9" height="9" mask="url(#0)"/></svg>"#
        ));
    }
}
