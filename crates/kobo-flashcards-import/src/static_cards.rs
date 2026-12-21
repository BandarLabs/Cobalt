//! Host-side preparation of large illustrations and static study fields.
//! The reader still decodes only bounded JPEG/PNG images.
use super::*;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbImage};
use std::io::Cursor;

fn invalid(reason: impl ToString) -> ImportError {
    ImportError::InvalidPackage(format!("card image: {}", reason.to_string()))
}

fn decode_image(bytes: &[u8]) -> Result<DynamicImage, ImportError> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(192 * 1024 * 1024);
    reader.limits(limits);
    if reader.format() == Some(ImageFormat::WebP) {
        let webp = image::codecs::webp::WebPDecoder::new(Cursor::new(bytes)).map_err(invalid)?;
        if webp.has_animation() {
            return Err(invalid("animated WebP is not supported"));
        }
    }
    if reader.format() == Some(ImageFormat::Gif) {
        use image::AnimationDecoder;
        let mut gif = image::codecs::gif::GifDecoder::new(Cursor::new(bytes)).map_err(invalid)?;
        let mut bounds = image::Limits::default();
        bounds.max_image_width = Some(8192);
        bounds.max_image_height = Some(8192);
        bounds.max_alloc = Some(96 * 1024 * 1024);
        gif.set_limits(bounds).map_err(invalid)?;
        let mut frames = gif.into_frames();
        let frame = frames
            .next()
            .ok_or_else(|| invalid("empty GIF"))?
            .map_err(invalid)?;
        if frames.next().is_some() {
            return Err(invalid("animated GIF is not supported"));
        }
        return Ok(DynamicImage::ImageRgba8(frame.into_buffer()));
    }
    let decoder = reader.into_decoder().map_err(invalid)?;
    let (w, h) = decoder.dimensions();
    if u64::from(w) * u64::from(h) > 60_000_000 {
        return Err(invalid("image exceeds the host pixel budget"));
    }
    DynamicImage::from_decoder(decoder).map_err(invalid)
}

fn jpeg(rgb: &RgbImage) -> Result<Vec<u8>, ImportError> {
    let mut output = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut output, 85)
        .encode_image(rgb)
        .map_err(invalid)?;
    Ok(output)
}

fn on_paper(original: DynamicImage, width: u32, height: u32) -> RgbImage {
    let sized = if original.width() > width || original.height() > height {
        original.thumbnail(width, height)
    } else {
        original
    };
    if !sized.color().has_alpha() {
        return sized.into_rgb8();
    }
    let mut paper = RgbImage::from_pixel(sized.width(), sized.height(), image::Rgb([255; 3]));
    for (pixel, rgba) in paper.pixels_mut().zip(sized.into_rgba8().pixels()) {
        let alpha = u16::from(rgba[3]);
        for (dst, src) in pixel.0.iter_mut().zip(rgba.0) {
            *dst = (255 - (255 - u16::from(src)) * alpha / 255) as u8;
        }
    }
    paper
}

pub(super) fn prepare_image(
    name: &str,
    bytes: &mut Vec<u8>,
    compact: bool,
    dense: bool,
) -> Result<(), ImportError> {
    let expected = media_type(name);
    let detected = sniff_media(bytes);
    let jpeg_alias = needs_jpeg_name(name);
    let target = if jpeg_alias { "image/jpeg" } else { expected };
    if matches!(target, "image/jpeg" | "image/png")
        && (matches!(
            detected,
            Some("image/jpeg" | "image/png" | "image/webp" | "image/gif")
        ))
        && (compact || bytes.len() as u64 > MAX_MEDIA_BYTES || detected != Some(target))
    {
        let original = decode_image(bytes)?;
        let pixels = u64::from(original.width()) * u64::from(original.height());
        let rgb = if dense {
            on_paper(original, 420, 315)
        } else {
            on_paper(original, 960, 720)
        };
        let smaller = if target == "image/jpeg" {
            jpeg(&rgb)?
        } else if dense {
            let grey = image::imageops::grayscale(&rgb);
            kobo_image::encode_png_grey(grey.width(), grey.height(), grey.as_raw())
                .map_err(invalid)?
        } else {
            kobo_image::encode_png_rgb(rgb.width(), rgb.height(), rgb.as_raw()).map_err(invalid)?
        };
        if smaller.len() < bytes.len()
            || detected != Some(target)
            || pixels > kobo_image::MAX_PIXELS
        {
            *bytes = smaller;
        }
    }
    validate_media_bytes(if jpeg_alias { "image.jpg" } else { name }, bytes)
}

pub(super) fn supports(nt: &anki::notetype::Notetype) -> bool {
    let fields: Vec<_> = nt.fields.iter().map(|f| f.name.as_str()).collect();
    match nt.name.as_str() {
        "Cloze Overlapping" => {
            fields.starts_with(&["Text", "Replace", "Answer", "Attached", "Overlapping"])
        }
        "Replace" => fields.starts_with(&["Front", "Replace", "Answer", "Attached", "Deck ID"]),
        "Image Occlusion Enhanced" => {
            fields.contains(&"Question Mask")
                && fields.contains(&"Answer Mask")
                && fields.contains(&"Image")
        }
        "Image Occlusion" => fields.starts_with(&["Occlusion", "Image", "Image size"]),
        _ => false,
    }
}

type Media = BTreeMap<String, Vec<u8>>;

fn store_image(media: &mut Media, bytes: Vec<u8>) -> Result<String, ImportError> {
    let name = format!("cobalt-study-{}.jpg", digest_hex(&bytes));
    if let Some(old) = media.get(&name) {
        if old != &bytes {
            return Err(invalid("generated image name collision"));
        }
    } else {
        if media.len() >= MAX_MEDIA_ENTRIES
            || media
                .values()
                .map(Vec::len)
                .sum::<usize>()
                .saturating_add(bytes.len())
                > MAX_EXPANDED_ARCHIVE_BYTES as usize
        {
            return Err(invalid("too much generated media"));
        }
        media.insert(name.clone(), bytes);
    }
    Ok(name)
}

fn source<'a>(media: &'a Media, name: &str) -> Result<&'a [u8], ImportError> {
    media
        .get(name)
        .map(Vec::as_slice)
        .ok_or_else(|| invalid("missing source image"))
}

fn needs_jpeg_name(name: &str) -> bool {
    matches!(media_type(name), "image/gif" | "image/webp")
        || name.ends_with(".jpe")
        || name.ends_with(".jpefixme")
}

/// The bundle has one image slot per side. Lay out all the source images
/// in reading order before the format's sorted attachment list is built.
pub(super) fn fit_side(
    mut names: Vec<String>,
    media: &mut Media,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Vec<String>, ImportError> {
    let images: Vec<_> = names
        .iter()
        .filter(|name| media_type(name).starts_with("image/") || needs_jpeg_name(name))
        .cloned()
        .collect();
    if images.len() < 2 {
        for name in &mut names {
            if needs_jpeg_name(name) {
                *name = store_image(media, source(media, name)?.to_vec())?;
            }
        }
        return Ok(names);
    }
    if images.len() > 16 {
        return Err(invalid(
            "more than 16 images on one side. Split this card in Anki.",
        ));
    }
    let count = images.len() as u32;
    let cols = if count <= 4 {
        2
    } else if count <= 9 {
        3
    } else {
        4
    };
    let rows = count.div_ceil(cols);
    let (width, height) = (960 / cols, (720 / rows).min(480));
    let mut canvas = RgbImage::from_pixel(cols * width, rows * height, image::Rgb([255; 3]));
    for (i, name) in images.iter().enumerate() {
        let bytes = source(media, name)?;
        let rgb = if media_type(name) == "image/svg+xml" {
            on_paper(decode_image(&rasterize_svg(bytes)?)?, width - 8, height - 8)
        } else {
            on_paper(decode_image(bytes)?, width - 8, height - 8)
        };
        let x = (i as u32 % cols) * width + (width - rgb.width()) / 2;
        let y = (i as u32 / cols) * height + (height - rgb.height()) / 2;
        image::imageops::replace(&mut canvas, &rgb, i64::from(x), i64::from(y));
    }
    names.retain(|name| !images.contains(name));
    names.push(store_image(media, jpeg(&canvas)?)?);
    diagnostics.push(diagnostic(
        "combined-images",
        "Multiple images share a single illustration in source order.",
    ));
    Ok(names)
}

/// Overlapping cards use paired replacement markers. Keep the marked
/// content in source order, without running the deck's shuffle script.
fn overlapping_text(raw: &str) -> String {
    let mut text = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some((prefix, tail)) = rest.split_once("[[r::") {
        let Some((body, after)) = tail.split_once("]]") else {
            break;
        };
        text.push_str(prefix);
        text.push_str(body);
        rest = after;
    }
    text.push_str(rest);
    text
}

/// The article text converter ignores soft breaks. In study fields these
/// often separate numbered steps or the two sides of a comparison.
fn study_text(html: &str) -> String {
    let mut marked = html.to_owned();
    for tag in ["<br>", "<br/>", "<br />", "<BR>", "<BR/>", "<BR />"] {
        marked = marked.replace(tag, "<p>");
    }
    kobo_html::to_text(&marked).replace("\n\n", "\n")
}

fn side(collection: &mut Collection, html: &str) -> Result<RenderedSide, ImportError> {
    Ok(RenderedSide {
        text: study_text(html),
        spans: Vec::new(),
        media: upstream_media_references(collection, html)?,
    })
}

// Render the transparent overlay over the illustration, never on its own.
// Use the same SVG policy as ordinary attachments and no URL/file resolver.
fn overlay(image: &mut RgbImage, bytes: &[u8]) -> Result<(), ImportError> {
    validate_svg_source(bytes)?;
    let options = resvg::usvg::Options {
        image_href_resolver: resvg::usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = resvg::usvg::Tree::from_data(bytes, &options).map_err(invalid)?;
    let (w, h) = image.dimensions();
    let mut layer = resvg::tiny_skia::Pixmap::new(w, h).ok_or_else(|| invalid("empty overlay"))?;
    let scale = resvg::tiny_skia::Transform::from_scale(
        w as f32 / tree.size().width(),
        h as f32 / tree.size().height(),
    );
    resvg::render(&tree, scale, &mut layer.as_mut());
    for (base, mask) in image.pixels_mut().zip(layer.pixels()) {
        for (channel, paint) in base
            .0
            .iter_mut()
            .zip([mask.red(), mask.green(), mask.blue()])
        {
            let visible = u16::from(*channel) * (255 - u16::from(mask.alpha())) / 255;
            *channel = paint.saturating_add(visible as u8);
        }
    }
    Ok(())
}

fn mask_rectangles(
    image: &mut RgbImage,
    raw: &str,
    ordinal: u16,
    answer: bool,
) -> Result<(), ImportError> {
    let shapes = anki::cloze::parse_image_occlusions(raw);
    let active = shapes
        .iter()
        .find(|o| o.ordinal == u32::from(ordinal))
        .ok_or_else(|| invalid("missing occlusion for this card"))?;
    let (w, h) = image.dimensions();
    for shape in &active.shapes {
        if shape.shape != "rect" {
            return Err(invalid("only rectangular occlusions are supported"));
        }
        let coord = |name, bound: u32| -> Result<u32, ImportError> {
            let value = shape
                .properties
                .iter()
                .find(|p| p.name == name)
                .ok_or_else(|| invalid("incomplete rectangle"))?
                .value
                .as_str();
            let frac = if value == "." {
                0.0
            } else {
                value.parse::<f32>().map_err(invalid)?
            };
            if !(0.0..=1.0).contains(&frac) {
                return Err(invalid("invalid occlusion coordinates"));
            }
            Ok((frac * bound as f32).round() as u32)
        };
        let (x, y) = (coord("left", w)?, coord("top", h)?);
        let right = (x + coord("width", w)?).min(w);
        let bottom = (y + coord("height", h)?).min(h);
        if x >= right || y >= bottom {
            return Err(invalid("empty occlusion"));
        }
        for row in y..bottom {
            for col in x..right {
                if !answer || row == y || row + 1 == bottom || col == x || col + 1 == right {
                    image.put_pixel(col, row, image::Rgb([32, 32, 32]));
                }
            }
        }
    }
    Ok(())
}

pub(super) fn render(
    collection: &mut Collection,
    nt: &anki::notetype::Notetype,
    note: &BundleNote,
    ord: i32,
    media: &mut Media,
) -> Result<(RenderedSide, RenderedSide), ImportError> {
    let ordinal = u16::try_from(ord)
        .ok()
        .and_then(|n| n.checked_add(1))
        .ok_or_else(|| invalid("invalid ordinal"))?;
    let field = |name: &str| {
        nt.fields
            .iter()
            .position(|f| f.name == name)
            .and_then(|i| note.fields.get(i))
            .map_or("", String::as_str)
    };
    let mut extra = String::new();
    for (f, content) in nt.fields.iter().zip(&note.fields) {
        if !content.is_empty()
            && (matches!(
                f.name.as_str(),
                "Attached" | "Remarks" | "Comments" | "Extra 1" | "Footer"
            ) || f.name.starts_with("Back Extra"))
        {
            extra.push_str("<br>");
            extra.push_str(content);
        }
    }
    match nt.name.as_str() {
        "Cloze Overlapping" | "Replace" => {
            let (q, a) = if nt.name == "Replace" {
                (field("Front").to_owned(), field("Answer").to_owned())
            } else {
                let prompt = overlapping_text(field("Text"));
                let cloze =
                    |front| anki::cloze::reveal_cloze_text(&prompt, ordinal, front).into_owned();
                (cloze(true), cloze(false))
            };
            let question = side(collection, &q)?;
            let mut answer = side(collection, &a)?;
            // Extra fields can contain remote reference thumbnails. Never
            // fetch them and never substitute them for the prompt.
            let references = MediaService::extract_media_files(
                collection,
                generic::String { val: extra.clone() },
            )
            .map_err(anki_import_error)?;
            let mut notes = RenderedSide {
                text: study_text(&extra),
                spans: Vec::new(),
                media: Vec::new(),
            };
            for reference in references.vals {
                let Ok(name) = canonical_media_name(&reference) else {
                    continue;
                };
                if !media.contains_key(&name) {
                    continue;
                }
                if name.ends_with(".jpe") || name.ends_with(".jpefixme") {
                    notes
                        .media
                        .push(store_image(media, source(media, &name)?.to_vec())?);
                } else if matches!(media_type(&name), "image/jpeg" | "image/png") {
                    notes.media.push(name);
                }
            }
            if !notes.text.is_empty() {
                answer.text.push_str("\n\n");
                answer.text.push_str(&notes.text);
            }
            if answer.media.is_empty() {
                answer.media.extend(notes.media.into_iter().take(1));
            }
            if question.text.is_empty() && question.media.is_empty() {
                return Err(invalid("empty question"));
            }
            Ok((question, answer))
        }
        _ => {
            let input = upstream_media_references(collection, field("Image"))?;
            let [name] = input.as_slice() else {
                return Err(invalid("occlusion requires one image"));
            };
            let original = on_paper(decode_image(source(media, name)?)?, 960, 720);
            let mut make = |answer| {
                let mut rgb = original.clone();
                if nt.name == "Image Occlusion Enhanced" {
                    let masks = upstream_media_references(
                        collection,
                        field(if answer {
                            "Answer Mask"
                        } else {
                            "Question Mask"
                        }),
                    )?;
                    let [mask] = masks.as_slice() else {
                        return Err(invalid("missing occlusion mask"));
                    };
                    overlay(&mut rgb, source(media, mask)?)?;
                } else {
                    mask_rectangles(&mut rgb, field("Occlusion"), ordinal, answer)?;
                }
                let text = if answer {
                    kobo_html::to_text(&extra)
                } else {
                    kobo_html::to_text(field("Header"))
                };
                let title = if answer {
                    "Revealed image"
                } else {
                    "Identify the hidden labels."
                };
                Ok(RenderedSide {
                    text: if text.is_empty() {
                        title.to_owned()
                    } else {
                        text
                    },
                    spans: Vec::new(),
                    media: vec![store_image(media, jpeg(&rgb)?)?],
                })
            };
            Ok((make(false)?, make(true)?))
        }
    }
}

/// Keep the original note intact. The display copy spells out a character
/// missing from the reader's fonts instead of displaying an empty square.
pub(super) fn readable_text(text: &str) -> Option<String> {
    use kobo_flashcards_format::card_text_font;
    if text.is_ascii() || card_text_font(text).is_ok() {
        return None;
    }
    let mut output = String::new();
    for c in text.chars() {
        if matches!(c, '\u{200b}' | '\u{feff}' | '\u{fe0f}') {
            continue;
        }
        if c.is_ascii() || card_text_font(&c.to_string()).is_ok() {
            output.push(c);
        } else {
            output.push_str(&format!("[U+{:04X}]", c as u32));
        }
    }
    Some(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_prompts_keep_clozes_and_separate_numbered_lines() {
        let raw = "[[r::1. {{c1::Gross}}]]<br><br>[[r::2. {{c1::Microscopic}}]]";
        let prompt = overlapping_text(raw);
        let side = |front| study_text(&anki::cloze::reveal_cloze_text(&prompt, 1, front));
        assert_eq!(side(true), "1. [...]\n2. [...]");
        assert_eq!(side(false), "1. Gross\n2. Microscopic");
        assert_eq!(overlapping_text("[[r::unfinished"), "[[r::unfinished");
        assert_eq!(study_text("A<BR />B<br/>C"), "A\nB\nC");
    }

    #[test]
    fn legacy_collection_filename_requires_explicit_replacement() {
        let file = Path::new("/tmp/collection.apkg");
        assert!(package_kind(file, ImportMode::MergeApkg).is_err());
        assert!(matches!(
            package_kind(file, ImportMode::ReplaceColpkg),
            Ok(PackageKind::Colpkg)
        ));
    }

    #[test]
    fn hidden_rectangle_is_revealed_on_the_answer_only() {
        let text = "{{c1::image-occlusion:rect:left=0.2:top=0.2:width=0.5:height=0.5}}";
        let mut question = RgbImage::from_pixel(20, 20, image::Rgb([255; 3]));
        let mut answer = question.clone();
        mask_rectangles(&mut question, text, 1, false).unwrap();
        mask_rectangles(&mut answer, text, 1, true).unwrap();
        assert_ne!(question.get_pixel(8, 8), answer.get_pixel(8, 8));
        assert_eq!(answer.get_pixel(8, 8).0, [255; 3]);
        assert_eq!(answer.get_pixel(1, 1), question.get_pixel(1, 1));
        assert!(mask_rectangles(&mut answer, text, 2, true).is_err());
    }

    #[test]
    fn static_gif_and_webp_are_prepared_with_a_supported_filename() {
        let image = DynamicImage::ImageRgb8(RgbImage::from_pixel(8, 8, image::Rgb([50, 70, 90])));
        for (filename, format) in [
            ("art.gif", ImageFormat::Gif),
            ("art.webp", ImageFormat::WebP),
        ] {
            let mut out = Cursor::new(Vec::new());
            image.write_to(&mut out, format).unwrap();
            let mut bytes = out.into_inner();
            prepare_image(filename, &mut bytes, false, false).unwrap();
            let mut media = Media::from([(filename.to_string(), bytes)]);
            let names = fit_side(vec![filename.to_owned()], &mut media, &mut vec![]).unwrap();
            assert_eq!(names.len(), 1);
            assert!(names[0].ends_with(".jpg"));
            kobo_image::decode(&media[&names[0]]).unwrap();
        }
    }

    #[test]
    fn unsupported_glyph_is_identifiable_and_supported_text_is_unchanged() {
        assert_eq!(readable_text("Year 2000"), None);
        assert_eq!(
            readable_text("Year\u{200b} 2000 🚀").as_deref(),
            Some("Year 2000 [U+1F680]")
        );
    }
}
