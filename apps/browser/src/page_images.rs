//! Bounded native image decoding for Page view. Data images come from the page itself; external images arrive as
//! already-fetched bytes (see `image_supply`). This module never touches the network.
use kobo_paint::careful::or_none;
use kobo_web_document::{basic_page::PartialStats, box_tree::BoxTree};
use std::collections::BTreeMap;

const MAX_BYTES: usize = 4 * 1024 * 1024;
pub(super) const MAX_PIXELS: u64 = 1_048_576;

/// Fetched external image bodies keyed by the `src` exactly as the page authored it.
pub(crate) type External = BTreeMap<String, Vec<u8>>;

fn raster_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if !crate::image_supply::supported_raster(bytes) {
        return None;
    }
    crate::decoder::size(bytes)
}

/// Decode each static SVG icon once, even when a page repeats the same logo.
pub(super) fn svg_picture(bytes: &[u8]) -> Option<kobo_image::Picture> {
    let raster = crate::svg_image::picture(bytes, None)?;
    let mut rgb = Vec::with_capacity(raster.rgba.len() / 4 * 3);
    for pixel in raster.rgba.chunks_exact(4) {
        let alpha = u16::from(pixel[3]);
        for &channel in &pixel[..3] {
            let white = (255 - alpha) * 255;
            rgb.push(u8::try_from((u16::from(channel) * alpha + white + 127) / 255).ok()?);
        }
    }
    kobo_image::Picture::from_rgb(raster.width, raster.height, rgb).ok()
}

pub(super) type Icons = BTreeMap<String, Option<kobo_image::Picture>>;

/// External image sizes are needed before layout. Leave unsupported sources
/// alone so the document can still use the original alt text.
pub(super) fn size_external(
    tree: &mut kobo_web_document::style_tree::StyleTree,
    external: &External,
) -> Icons {
    let mut icons = Icons::new();
    if external.is_empty() {
        return icons;
    }
    for node in &mut tree.nodes {
        let Some(facts) = node.image.as_mut() else {
            continue;
        };
        if facts.src_data_uri.is_some() {
            continue;
        }
        let Some(src) = facts.src_external.as_ref() else {
            continue;
        };
        let Some(body) = external.get(src) else {
            continue;
        };
        if let Some((w, h)) = raster_size(body) {
            if w > 0 && h > 0 {
                facts.external_dims = Some((w, h));
            }
        } else if icons.contains_key(src)
            || (icons.len() < crate::image_supply::MAX_IMAGES && crate::svg_image::sniff(body))
        {
            let icon = icons
                .entry(src.clone())
                .or_insert_with(|| svg_picture(body));
            if let Some(icon) = icon {
                facts.external_dims = Some((icon.width(), icon.height()));
                if node.style.width == kobo_web_document::computed_style::Length::Auto {
                    node.style.width = kobo_web_document::computed_style::Length::Px(icon.width());
                }
            }
        }
    }
    icons
}

pub(super) fn prepare(
    tree: &BoxTree,
    stats: &mut PartialStats,
    external: &External,
    icons: &Icons,
) -> BTreeMap<
    usize,
    (
        kobo_web_document::display_list::Rgb,
        Option<kobo_image::Picture>,
    ),
> {
    let mut images = BTreeMap::new();
    let mut pixels_left = MAX_PIXELS;
    let mut bytes_left = MAX_BYTES;
    let mut index = 0;
    for node in &tree.boxes {
        if node.kind != kobo_web_document::box_tree::BoxKind::Image {
            continue;
        }
        let (red, green, blue) = kobo_web_document::basic_page::image_sentinel(index);
        index += 1;
        let marker = kobo_web_document::display_list::Rgb(red, green, blue);
        let result = or_none(|| {
            let source = node.source?;
            let facts = node.image.as_ref()?;
            let bytes: std::borrow::Cow<'_, [u8]> = if let Some(uri) = facts.src_data_uri.as_deref()
            {
                decode_uri(uri, bytes_left)?.into()
            } else {
                let body = external.get(facts.src_external.as_deref()?)?;
                if body.len() > bytes_left {
                    return None;
                }
                body.as_slice().into()
            };
            bytes_left = bytes_left.checked_sub(bytes.len())?;
            if let Some(icon) = facts.src_external.as_ref().and_then(|src| icons.get(src)) {
                let icon = icon.as_ref()?;
                pixels_left =
                    pixels_left.checked_sub(u64::from(icon.width()) * u64::from(icon.height()))?;
                return Some((source, icon.clone()));
            }
            let (w, h) = raster_size(&bytes)?;
            let pixels = u64::from(w).checked_mul(u64::from(h))?;
            if pixels == 0 || pixels > pixels_left {
                return None;
            }
            let picture = kobo_image::decode_colour(&bytes).ok()?;
            pixels_left -= pixels;
            Some((source, picture))
        });
        if let Some((source, picture)) = result {
            images.insert(source, (marker, Some(picture)));
            *stats
                .approximations
                .entry("native-image-marker-geometry")
                .or_default() += 1;
        } else {
            if let Some(source) = node.source {
                images.insert(source, (marker, None));
            }
            *stats.skips.entry("native-image-unavailable").or_default() += 1;
        }
    }
    images
}

/// Pending network pictures use the HTML dimensions until decoding.
/// A large placeholder must not cover several screens with a blank link.
pub(super) fn fit_placeholders(tree: &mut BoxTree, width: u32, height: u32) {
    use kobo_web_document::{box_tree::BoxKind, computed_style::Length};
    for node in &mut tree.boxes {
        if node.kind != BoxKind::Image
            || !node
                .image
                .as_ref()
                .is_some_and(|facts| facts.src_external.is_some() && facts.external_dims.is_none())
        {
            continue;
        }
        let Length::Px(w) = node.style.width else {
            continue;
        };
        let h = node.style.padding_top;
        if w <= width && h <= height {
            continue;
        }
        // Leave room for the marker border and for a page-turn gesture.
        let (w, h) = kobo_image::fitted_size((w, h), width.saturating_sub(2), height - height / 4);
        node.style.width = Length::Px(w);
        node.style.padding_top = h;
    }
}

/// Page-view-only fit. Keep the engine's offline marker contract unchanged.
/// Width comes from the actual first layout, so a narrow parent is respected.
/// One re-layout is enough for ordinary blocks; this remains counted basic
/// marker geometry, not a replaced-element CSS conformance claim.
pub(super) fn fit_geometry(
    tree: &mut BoxTree,
    commands: &[kobo_web_document::display_list::Command],
    images: &BTreeMap<
        usize,
        (
            kobo_web_document::display_list::Rgb,
            Option<kobo_image::Picture>,
        ),
    >,
) -> bool {
    let mut changed = false;
    for index in 0..tree.boxes.len() {
        let node = &tree.boxes[index];
        if node.kind != kobo_web_document::box_tree::BoxKind::Image {
            continue;
        }
        let Some(source) = node.source else {
            continue;
        };
        let Some((marker, picture)) = images.get(&source) else {
            continue;
        };
        let Some(image) = picture else {
            // A valid header gives us dimensions even if the image cannot
            // be decoded within the page budget. Keep the alt text or a
            // small visible link target instead of a screen of white.
            if node
                .image
                .as_ref()
                .is_some_and(|f| f.external_dims.is_some())
            {
                let node = &mut tree.boxes[index];
                node.style.height = kobo_web_document::computed_style::Length::Auto;
                if node.children.is_empty() {
                    node.style.padding_top = node.style.padding_top.min(32);
                    node.style.background_color = Some(0x00d0_d0d0);
                } else {
                    node.style.padding_top = 0;
                }
                changed = true;
            }
            continue;
        };
        let width = commands.iter().find_map(|command| match command {
            kobo_web_document::display_list::Command::Fill {
                rect,
                color,
                source: origin,
            } if origin.node == Some(source) && color == marker => Some(rect.width),
            _ => None,
        });
        // Zero-area fills are omitted by the painter. A directly containing
        // normal block with an explicit zero content width still tells us
        // enough to collapse the successful image without touching fallback.
        let width = width.or_else(|| {
            let parent = node.parent.and_then(|p| tree.boxes.get(p))?;
            (parent.kind == kobo_web_document::box_tree::BoxKind::Block
                && parent.style.width == kobo_web_document::computed_style::Length::Px(0))
            .then_some(0)
        });
        let Some(width) = width else {
            continue;
        };
        let (_, height) = kobo_image::fitted_size(
            (image.width(), image.height()),
            width.min(image.width()),
            4096,
        );
        if node.style.padding_top != height || !node.children.is_empty() {
            let node = &mut tree.boxes[index];
            node.style.padding_top = height;
            // Successful decode replaces alt content in layout as well as paint.
            // The detached text box remains inert in the arena; failed images
            // are untouched and keep their readable fallback.
            node.children.clear();
            changed = true;
        }
    }
    changed
}

/// Background resources share the page's source/body caps. Decode only actual paint requests.
pub(crate) fn bg_bitmaps(
    tree: &kobo_web_document::style_tree::StyleTree,
    commands: &[kobo_web_document::display_list::Command],
    external: &External,
    stats: &mut PartialStats,
) -> BTreeMap<usize, kobo_web_document::bg_image::Bitmap> {
    use kobo_web_document::bg_image::Bitmap;
    let mut out = BTreeMap::new();
    let mut bytes_left = MAX_BYTES;
    let mut pixels_left = MAX_PIXELS;
    let requests = kobo_web_document::bg_requests::requests(tree, commands);
    if requests.len() > 256 {
        *stats
            .skips
            .entry("background-image-request-limit")
            .or_default() += requests.len() - 256;
    }
    for request in requests.into_iter().take(256) {
        let bitmap = or_none(|| {
            let owned;
            let bytes = if request.url.starts_with("data:") {
                owned = decode_background_uri(&request.url, bytes_left)?;
                owned.as_slice()
            } else {
                external.get(&request.url)?.as_slice()
            };
            bytes_left = bytes_left.checked_sub(bytes.len())?;
            let bitmap = if crate::svg_image::sniff(bytes) {
                let first = crate::svg_image::picture(bytes, None)?;
                let intrinsic = (first.width, first.height);
                let target = request.tile(intrinsic)?;
                let raster = if target == intrinsic {
                    first
                } else {
                    crate::svg_image::picture(bytes, Some(target))?
                };
                Bitmap {
                    width: raster.width,
                    height: raster.height,
                    rgba: raster.rgba,
                }
            } else {
                let (w, h) = raster_size(bytes)?;
                let pixels = u64::from(w) * u64::from(h);
                if pixels == 0 || pixels > pixels_left {
                    return None;
                }
                let image = image::load_from_memory(bytes).ok()?.to_rgba8();
                Bitmap {
                    width: w,
                    height: h,
                    rgba: image.into_raw(),
                }
            };
            let pixels = u64::from(bitmap.width) * u64::from(bitmap.height);
            pixels_left = pixels_left.checked_sub(pixels)?;
            Some(bitmap)
        });
        if let Some(bitmap) = bitmap {
            out.insert(request.node, bitmap);
        } else {
            *stats
                .skips
                .entry("background-image-unavailable")
                .or_default() += 1;
        }
    }
    out
}
fn decode_background_uri(uri: &str, budget: usize) -> Option<Vec<u8>> {
    let (header, payload) = uri.split_once(',')?;
    let h = header.to_ascii_lowercase();
    if matches!(
        h.as_str(),
        "data:image/svg+xml" | "data:image/svg+xml;charset=utf-8"
    ) {
        if payload.len() > budget.min(crate::svg_image::MAX_BYTES) * 3 {
            return None;
        }
        let mut out = Vec::new();
        let b = payload.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'%' {
                out.push(
                    u8::from_str_radix(std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?, 16).ok()?,
                );
                i += 3;
            } else {
                out.push(b[i]);
                i += 1;
            }
            if out.len() > budget.min(crate::svg_image::MAX_BYTES) {
                return None;
            }
        }
        return Some(out);
    }
    if ![
        "data:image/png;base64",
        "data:image/jpeg;base64",
        "data:image/webp;base64",
        "data:image/svg+xml;base64",
    ]
    .contains(&h.as_str())
    {
        return None;
    }
    decode_uri(&format!("data:image/png;base64,{payload}"), budget)
}

fn decode_uri(uri: &str, budget: usize) -> Option<Vec<u8>> {
    let (header, payload) = uri.split_once(',')?;
    if ![
        "data:image/png;base64",
        "data:image/jpeg;base64",
        "data:image/webp;base64",
        "data:image/avif;base64",
    ]
    .iter()
    .any(|h| header.eq_ignore_ascii_case(h))
    {
        return None;
    }
    let bytes = payload.as_bytes();
    if bytes.len() % 4 != 0 || bytes.len() / 4 * 3 > budget.saturating_add(2) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let count = bytes.len() / 4;
    for (i, chunk) in bytes.chunks_exact(4).enumerate() {
        let pad = usize::from(chunk[3] == b'=') + usize::from(chunk[2] == b'=');
        if (pad > 0 && i + 1 != count) || (chunk[2] == b'=' && chunk[3] != b'=') {
            return None;
        }
        let mut n = 0_u32;
        for (j, &b) in chunk.iter().enumerate() {
            let value = match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' if j >= 4 - pad => 0,
                _ => return None,
            };
            n = (n << 6) | u32::from(value);
        }
        if (pad == 2 && n & 0xffff != 0) || (pad == 1 && n & 0xff != 0) {
            return None;
        }
        out.push(n.to_be_bytes()[1]);
        if pad < 2 {
            out.push(n.to_be_bytes()[2]);
        }
        if pad < 1 {
            out.push(n.to_be_bytes()[3]);
        }
    }
    (out.len() <= budget).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_data_uri_percent_and_base64_are_bounded() {
        assert_eq!(
            decode_background_uri("data:image/svg+xml,%3Csvg%3E", 10),
            Some(b"<svg>".to_vec())
        );
        assert!(decode_background_uri("data:image/svg+xml,%GG", 10).is_none());
        assert!(decode_background_uri("data:image/svg+xml,%3Csvg%3E", 4).is_none());
        assert!(decode_background_uri("data:text/html;base64,PHN2Zz4=", 10).is_none());
    }
    #[test]
    fn strict_base64_and_resource_budgets() {
        assert_eq!(
            decode_uri("data:image/png;base64,AQID", 3),
            Some(vec![1, 2, 3])
        );
        assert_eq!(
            decode_uri("data:image/jpeg;base64,AQI=", 2),
            Some(vec![1, 2])
        );
        assert_eq!(decode_uri("data:image/png;base64,AQ==", 1), Some(vec![1]));
        for uri in [
            "data:image/svg+xml;base64,AQID",
            "data:image/png,AQID",
            "data:image/png;base64,AQ=Z",
            "data:image/png;base64,AQ==AQ==",
            "data:image/png;base64,AR==",
            "data:image/png;base64,AQJ=",
            "data:image/png;base64, AQID",
            "data:image/png;base64,AQ",
        ] {
            assert!(decode_uri(uri, 10).is_none(), "{uri}");
        }
        assert!(decode_uri("data:image/png;base64,AQID", 2).is_none());
    }

    #[test]
    fn canonical_padding_bits_are_checked_exhaustively() {
        const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        for byte in 0..=255_u32 {
            for low in 0..16 {
                let uri = format!(
                    "data:image/png;base64,{}{}==",
                    char::from(A[(byte >> 2) as usize]),
                    char::from(A[((byte & 3) * 16 + low) as usize])
                );
                let decoded = decode_uri(&uri, 1);
                if low == 0 {
                    assert_eq!(decoded, Some(vec![u8::try_from(byte).unwrap()]));
                } else {
                    assert!(decoded.is_none());
                }
            }
        }
        for pair in 0..=65535_u32 {
            for low in 0..4 {
                let uri = format!(
                    "data:image/jpeg;base64,{}{}{}=",
                    char::from(A[(pair >> 10) as usize]),
                    char::from(A[((pair >> 4) & 63) as usize]),
                    char::from(A[((pair & 15) * 4 + low) as usize])
                );
                let decoded = decode_uri(&uri, 2);
                if low == 0 {
                    assert_eq!(
                        decoded,
                        Some(u16::try_from(pair).unwrap().to_be_bytes().to_vec())
                    );
                } else {
                    assert!(decoded.is_none());
                }
            }
        }
    }
}
