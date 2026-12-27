//! Only the static subset used by `LaTeXML` diagrams. Build a new drawing
//! from paths, groups and labels. No CSS, links, filters or external assets.
use kobo_html::{attribute, element_name};
use resvg::{tiny_skia, usvg};
use std::fmt::Write;
use std::sync::{Arc, OnceLock};

pub(super) fn fonts() -> Arc<usvg::fontdb::Database> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_font_data(kobo_text::SERIF_FONT.to_vec());
            // For the letters a label needs and a book does not: Greek,
            // script and arrows. Without a second face to look in they were
            // left out, and a map out of `Diff(M, Σ)` went out of `Diff(M, )`.
            db.load_font_data(kobo_text::MONO_FONT.to_vec());
            db.set_serif_family("Literata");
            Arc::new(db)
        })
        .clone()
}

fn copy_attribute(output: &mut String, tag: &str, key: &str) -> Option<()> {
    if let Some(value) = attribute(tag, key) {
        if !value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b" .#,-+()\t\n".contains(&c))
            || value.contains("url(")
        {
            return None;
        }
        write!(output, " {key}=\"{value}\"").ok()?;
    }
    Some(())
}

fn label(out: &mut String, tag: &str, body: &str) -> Option<()> {
    let text = if let Some(at) = body.find("<math") {
        let end = body[at..].find("</math>")? + at + 7;
        kobo_html::math::render(&body[at..end])
    } else {
        kobo_html::to_text(body)
    };
    let width = attribute(tag, "width")?.parse::<f32>().ok()?;
    let height = attribute(tag, "height")?.parse::<f32>().ok()?;
    if !width.is_finite() || !height.is_finite() || text.len() > 1024 {
        return None;
    }
    let chars = u16::try_from(text.chars().count()).ok()?.max(1);
    let em = (width / (0.56 * f32::from(chars)))
        .min(height)
        .clamp(3.0, 16.0);
    out.push_str("<text fill=\"black\" stroke=\"none\"");
    copy_attribute(out, tag, "transform")?;
    let escaped = in_two_faces(text.trim());
    write!(
        out,
        " font-size=\"{em}\" text-anchor=\"middle\" x=\"{}\" y=\"{}\">{escaped}</text>",
        width / 2.0,
        height * 0.5 + em * 0.32
    )
    .ok()
}

/// The words of a label, with the letters the serif lacks sent to the face
/// that has them.
///
/// Left to find that face itself, the renderer sets the whole label in it,
/// and one `Σ` turned the words beside it into typewriting.
fn in_two_faces(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut away = false;
    for character in text.chars() {
        let elsewhere = character > '\u{36f}' && !('\u{2010}'..='\u{2044}').contains(&character);
        if elsewhere != away {
            out.push_str(if elsewhere {
                "<tspan font-family=\"DejaVu Sans Mono\">"
            } else {
                "</tspan>"
            });
            away = elsewhere;
        }
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(character),
        }
    }
    if away {
        out.push_str("</tspan>");
    }
    out
}

fn static_svg(mut input: &str) -> Option<String> {
    let mut svg = String::new();
    let mut depth = 0_u32;
    for _ in 0..2048 {
        let (_, tail) = input.split_once('<')?;
        let (tag, rest) = tail.split_once('>')?;
        input = rest;
        let name = element_name(tag);
        match name.as_str() {
            "svg" if tag.starts_with('/') => {
                svg.push_str("</svg>");
                return Some(svg);
            }
            "svg" if svg.is_empty() => {
                svg.push_str("<svg xmlns=\"http://www.w3.org/2000/svg\"");
                for key in ["width", "height", "viewBox"] {
                    copy_attribute(&mut svg, tag, key)?;
                }
                svg.push('>');
            }
            "g" if tag.starts_with('/') => {
                depth = depth.checked_sub(1)?;
                svg.push_str("</g>");
            }
            "path" if tag.starts_with('/') => {}
            "g" | "path" => {
                write!(svg, "<{name}").ok()?;
                for key in [
                    "transform",
                    "stroke",
                    "fill",
                    "stroke-width",
                    "stroke-dasharray",
                    "stroke-linecap",
                    "stroke-linejoin",
                    "d",
                ] {
                    copy_attribute(&mut svg, tag, key)?;
                }
                if attribute(tag, "style").is_some_and(|style| style.contains("fill:none"))
                    && attribute(tag, "fill").is_none()
                {
                    svg.push_str(" fill=\"none\"");
                }
                if name == "path" || tag.ends_with('/') {
                    svg.push_str("/>");
                } else {
                    depth += 1;
                    if depth > 40 {
                        return None;
                    }
                    svg.push('>');
                }
            }
            "foreignobject" => {
                let (body, remaining) = input.split_once("</foreignObject>")?;
                input = remaining;
                label(&mut svg, tag, body)?;
            }
            _ => return None,
        }
    }
    None
}

#[allow(
    clippy::cast_precision_loss,
    reason = "raster dimensions are bounded by the panel"
)]
pub(super) fn draw(bytes: &[u8], bounds: (u32, u32)) -> Option<Vec<u8>> {
    if bytes.len() > 256 * 1024 {
        return None;
    }
    let svg = static_svg(std::str::from_utf8(bytes).ok()?)?;
    let options = usvg::Options {
        fontdb: fonts(),
        font_family: "Literata".into(),
        // Every letter has already been given a face that has it. Left to look
        // for one, the renderer moves the whole label to it.
        font_resolver: usvg::FontResolver {
            select_font: usvg::FontResolver::default_font_selector(),
            select_fallback: Box::new(|_, _, _| None),
        },
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(&svg, &options).ok()?;
    // LaTeXML uses overflow="visible" and often places every arrow
    // outside the nominal viewport. Fit the painted bounds including ink.
    let size = tree.root().abs_layer_bounding_box();
    let scale = (bounds.0 as f32 / size.width())
        .min(bounds.1 as f32 / size.height())
        .min(4.0);
    let fit = tiny_skia::Size::from_wh(size.width() * scale, size.height() * scale)?.to_int_size();
    if fit.width() > bounds.0 || fit.height() > bounds.1 {
        return None;
    }
    let mut pix = tiny_skia::Pixmap::new(fit.width(), fit.height())?;
    pix.fill(tiny_skia::Color::WHITE);
    resvg::render(
        &tree,
        tiny_skia::Transform::from_row(
            scale,
            0.0,
            0.0,
            scale,
            -size.x() * scale,
            -size.y() * scale,
        ),
        &mut pix.as_mut(),
    );
    let rgb = pix
        .data()
        .chunks_exact(4)
        .flat_map(|p| p[..3].iter().copied())
        .collect::<Vec<_>>();
    kobo_image::encode_png_rgb(fit.width(), fit.height(), &rgb).ok()
}

#[cfg(test)]
mod tests {
    use super::draw;

    #[test]
    fn a_greek_or_script_letter_in_a_label_is_drawn() {
        let labelled = |letter: &str| {
            draw(
                format!(
                    r#"<svg width="60" height="20" viewBox="0 0 60 20"><path d="M 0 0 L 60 0 L 60 20" fill="none" stroke="black"/><foreignObject width="40" height="14" transform="translate(8,3)"><span>{letter}</span></foreignObject></svg>"#
                )
                .as_bytes(),
                (240, 80),
            )
            .expect("a diagram")
        };
        let blank = labelled(" ");
        let words = |label: &str| super::in_two_faces(label);
        assert_eq!(
            words("Diff(M,Σ)"),
            "Diff(M,<tspan font-family=\"DejaVu Sans Mono\">Σ</tspan>)"
        );
        assert_eq!(words("a<b"), "a&lt;b");
        for letter in ["Σ", "δ", "∂", "↦", "⊗"] {
            assert!(labelled(letter) != blank, "{letter} left a gap");
        }
    }

    #[test]
    fn overflow_is_fitted_and_document_resources_are_never_loaded() {
        let svg=br#"<svg width="10" height="10"><g transform="translate(100,100)"><path d="M0 0H40V40H0Z"/></g></svg>"#;
        let picture = kobo_image::decode(&draw(svg, (120, 120)).expect("fitted")).unwrap();
        assert!(picture.grey().iter().any(|&g| g < 128));
        assert!(draw(
            br#"<svg width="1" height="1"><image href="remote.png"/></svg>"#,
            (120, 120)
        )
        .is_none());
    }

    fn refused(svg: &str) {
        assert!(draw(svg.as_bytes(), (90, 90)).is_none());
    }

    #[test]
    fn drawings_that_refer_to_themselves_are_not_drawn() {
        for file in [
            include_str!("../../kobo-svg/drawings/three-masks.svg"),
            include_str!("../../kobo-svg/drawings/three-clip-paths.svg"),
            include_str!("../../kobo-svg/drawings/pattern-in-its-own-fill.svg"),
            include_str!("../../kobo-svg/drawings/clip-path-and-mask.svg"),
            include_str!("../../kobo-svg/drawings/clip-path-mask-and-pattern.svg"),
        ] {
            refused(file);
        }
    }

    #[test]
    fn nine_thousand_nested_groups_are_not_drawn() {
        refused(&format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 9 9">{}<rect width="9" height="9"/>{}</svg>"#,
            "<g>".repeat(9000),
            "</g>".repeat(9000)
        ));
    }
}
