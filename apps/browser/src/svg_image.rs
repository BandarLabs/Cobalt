//! Deliberately small, fail-closed SVG path renderer, not a general SVG engine.
//! No external resources, CSS, script, text, filters, transforms, stroke or animation.
//! Every unknown element/attribute refuses the entire image, never a partial success.
use svgtypes::{PathParser, PathSegment};
pub const MAX_BYTES: usize = 64 * 1024;
const MAX_SEGMENTS: usize = 512;
const MAX_PATHS: usize = 32;
const MAX_PIXELS: u64 = 256 * 256;
#[derive(Debug)]
pub struct Raster {
    pub width: u32,
    pub height: u32,
    /// Straight RGBA, transparent outside paths.
    pub rgba: Vec<u8>,
}
fn number(s: &str) -> Option<f32> {
    let n = s.parse::<f32>().ok()?;
    (n.is_finite() && n.abs() <= 100_000.0).then_some(n)
}
fn list(s: &str) -> Option<Vec<f32>> {
    s.split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|s| !s.is_empty())
        .map(number)
        .collect()
}
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "dimensions are positive, finite and bounded before conversion"
)]
fn dimensions(root: roxmltree::Node<'_, '_>) -> Option<(u32, u32, [f32; 4])> {
    let vb = root.attribute("viewBox").and_then(list);
    let w = root
        .attribute("width")
        .and_then(number)
        .or_else(|| vb.as_ref()?.get(2).copied())?;
    let h = root
        .attribute("height")
        .and_then(number)
        .or_else(|| vb.as_ref()?.get(3).copied())?;
    if w <= 0.0 || h <= 0.0 || w > 256.0 || h > 256.0 || w.fract() != 0.0 || h.fract() != 0.0 {
        return None;
    }
    let view = if let Some(v) = vb {
        let v: [f32; 4] = v.try_into().ok()?;
        if v[2] < 0.01 || v[3] < 0.01 {
            return None;
        }
        v
    } else {
        [0.0, 0.0, w, h]
    };
    Some((w as u32, h as u32, view))
}
pub fn sniff(bytes: &[u8]) -> bool {
    bytes.len() <= MAX_BYTES
        && std::str::from_utf8(bytes).is_ok_and(|s| {
            s.trim_start().starts_with("<svg") || s.trim_start().starts_with("<?xml")
        })
}
#[expect(
    clippy::too_many_lines,
    clippy::many_single_char_names,
    reason = "the path parser keeps the SVG coordinates and commands together"
)]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "path coordinates and image dimensions are bounded, and alpha is clamped to a byte"
)]
pub fn render(bytes: &[u8], target: Option<(u32, u32)>) -> Option<Raster> {
    if !sniff(bytes) {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    // Explicit DTD/entity refusal even though the XML library does not resolve external entities.
    if text.contains("<!DOCTYPE") || text.contains("<!ENTITY") {
        return None;
    }
    let doc = roxmltree::Document::parse(text).ok()?;
    let root = doc.root_element();
    if root.tag_name().name() != "svg"
        || root.tag_name().namespace() != Some("http://www.w3.org/2000/svg")
    {
        return None;
    }
    if root.attributes().any(|a| {
        a.namespace().is_some()
            || ![
                "width",
                "height",
                "viewBox",
                "fill",
                "preserveAspectRatio",
                "version",
            ]
            .contains(&a.name())
    }) {
        return None;
    }
    if root
        .attribute("version")
        .is_some_and(|v| v != "1.1" && v != "1.0")
    {
        return None;
    }
    let aspect = root
        .attribute("preserveAspectRatio")
        .unwrap_or("xMidYMid meet");
    if !["xMidYMid meet", "xMidYMid", "none"].contains(&aspect) {
        return None;
    }
    let (iw, ih, v) = dimensions(root)?;
    let (w, h) = target.unwrap_or((iw, ih));
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS || w > 512 || h > 512 {
        return None;
    }
    let sx = w as f32 / v[2];
    let sy = h as f32 / v[3];
    let (sx, sy, dx, dy) = if aspect == "none" {
        (sx, sy, 0.0, 0.0)
    } else {
        let s = sx.min(sy);
        (
            s,
            s,
            (w as f32 - v[2] * s) / 2.0,
            (h as f32 - v[3] * s) / 2.0,
        )
    };
    let transform =
        tiny_skia::Transform::from_row(sx, 0.0, 0.0, sy, dx - v[0] * sx, dy - v[1] * sy);
    let mut pix = tiny_skia::Pixmap::new(w, h)?;
    let mut paths = 0;
    let mut segments = 0;
    for node in root.children() {
        if node.is_comment() {
            continue;
        }
        if node.is_text() {
            if node.text()?.trim().is_empty() {
                continue;
            }
            return None;
        }
        if !node.is_element()
            || node.tag_name().namespace() != root.tag_name().namespace()
            || node.tag_name().name() != "path"
        {
            return None;
        }
        paths += 1;
        if paths > MAX_PATHS {
            return None;
        }
        if node.attributes().any(|a| {
            a.namespace().is_some()
                || !["d", "fill", "fill-rule", "opacity", "fill-opacity"].contains(&a.name())
        }) || node
            .children()
            .any(|n| !n.is_text() || n.text().is_some_and(|t| !t.trim().is_empty()))
        {
            return None;
        }
        let fill = node
            .attribute("fill")
            .or_else(|| root.attribute("fill"))
            .unwrap_or("black");
        let rule = match node.attribute("fill-rule").unwrap_or("nonzero") {
            "nonzero" => tiny_skia::FillRule::Winding,
            "evenodd" => tiny_skia::FillRule::EvenOdd,
            _ => return None,
        };
        let mut pb = tiny_skia::PathBuilder::new();
        let (mut x, mut y) = (0.0f32, 0.0f32);
        let mut start = None;
        for segment in PathParser::from(node.attribute("d")?) {
            segments += 1;
            if segments > MAX_SEGMENTS {
                return None;
            }
            let point = |abs: bool, a: f64, b: f64| -> Option<(f32, f32)> {
                if !a.is_finite() || !b.is_finite() || a.abs() > 100_000.0 || b.abs() > 100_000.0 {
                    return None;
                }
                let (a, b) = (a as f32, b as f32);
                let (a, b) = if abs { (a, b) } else { (x + a, y + b) };
                (a.abs() <= 100_000.0 && b.abs() <= 100_000.0).then_some((a, b))
            };
            match segment.ok()? {
                PathSegment::MoveTo { abs, x: a, y: b } => {
                    (x, y) = point(abs, a, b)?;
                    pb.move_to(x, y);
                    start = Some((x, y));
                }
                PathSegment::LineTo { abs, x: a, y: b } => {
                    start?;
                    (x, y) = point(abs, a, b)?;
                    pb.line_to(x, y);
                }
                PathSegment::HorizontalLineTo { abs, x: a } => {
                    start?;
                    let (nx, _) = point(abs, a, if abs { f64::from(y) } else { 0.0 })?;
                    x = nx;
                    pb.line_to(x, y);
                }
                PathSegment::VerticalLineTo { abs, y: b } => {
                    start?;
                    let (_, ny) = point(abs, if abs { f64::from(x) } else { 0.0 }, b)?;
                    y = ny;
                    pb.line_to(x, y);
                }
                PathSegment::CurveTo {
                    abs,
                    x1,
                    y1,
                    x2,
                    y2,
                    x: a,
                    y: b,
                } => {
                    start?;
                    let (a1, b1) = point(abs, x1, y1)?;
                    let (a2, b2) = point(abs, x2, y2)?;
                    let (a, b) = point(abs, a, b)?;
                    pb.cubic_to(a1, b1, a2, b2, a, b);
                    x = a;
                    y = b;
                }
                PathSegment::Quadratic {
                    abs,
                    x1,
                    y1,
                    x: a,
                    y: b,
                } => {
                    start?;
                    let (a1, b1) = point(abs, x1, y1)?;
                    let (a, b) = point(abs, a, b)?;
                    pb.quad_to(a1, b1, a, b);
                    x = a;
                    y = b;
                }
                PathSegment::ClosePath { .. } => {
                    (x, y) = start?;
                    pb.close();
                }
                _ => return None,
            }
        }
        let path = pb.finish()?;
        let bounds = path.bounds();
        if [
            bounds.left() * sx + dx - v[0] * sx,
            bounds.right() * sx + dx - v[0] * sx,
            bounds.top() * sy + dy - v[1] * sy,
            bounds.bottom() * sy + dy - v[1] * sy,
        ]
        .iter()
        .any(|v| !v.is_finite() || v.abs() > 8192.0)
        {
            return None;
        }
        if fill == "none" {
            continue;
        }
        let color: svgtypes::Color = fill.parse().ok()?;
        let mut alpha = f32::from(color.alpha) / 255.0;
        for attr in ["opacity", "fill-opacity"] {
            if let Some(value) = node.attribute(attr) {
                let a = number(value)?;
                if !(0.0..=1.0).contains(&a) {
                    return None;
                }
                alpha *= a;
            }
        }
        let mut paint = tiny_skia::Paint::default();
        paint.set_color_rgba8(
            color.red,
            color.green,
            color.blue,
            (alpha * 255.0).round() as u8,
        );
        paint.anti_alias = true;
        pix.fill_path(&path, &paint, rule, transform, None);
    }
    if paths == 0 {
        return None;
    }
    let mut rgba = Vec::with_capacity(w as usize * h as usize * 4);
    for p in pix.pixels() {
        let c = p.demultiply();
        rgba.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    Some(Raster {
        width: w,
        height: h,
        rgba,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    const TRI:&[u8]=br##"<svg height="32" viewBox="0 0 32 16" width="32" xmlns="http://www.w3.org/2000/svg"><path d="m2 27 14-29 14 29z" fill="#999"/></svg>"##;
    #[test]
    fn generic_paths_alpha_and_viewbox() {
        let r = render(TRI, Some((10, 10))).unwrap();
        assert_eq!((r.width, r.height), (10, 10));
        assert!(r.rgba.chunks_exact(4).any(|p| p[3] > 0 && p[0] == 153));
        assert!(r.rgba.chunks_exact(4).any(|p| p[3] == 0));
    }
    #[test]
    fn refusal_is_whole_not_partial() {
        for tail in [
            "<script/>",
            "<rect width='2'/>",
            "<path d='M0 0 A3 3 0 0 0 4 4'/>",
            "<image href='https://evil.test/a'/>",
        ] {
            let s=format!("<svg width='10' height='10' xmlns='http://www.w3.org/2000/svg'><path d='M0 0L10 0L10 10z'/>{tail}</svg>");
            assert!(render(s.as_bytes(), None).is_none());
        }
    }
    #[test]
    fn bounds_and_attributes_fail_closed() {
        assert!(render(TRI, Some((1000, 1000))).is_none());
        for attr in [
            "transform='scale(2)'",
            "style='fill:red'",
            "stroke='red'",
            "fill='url(x)'",
            "opacity='NaN'",
        ] {
            let s=format!("<svg width='10' height='10' xmlns='http://www.w3.org/2000/svg'><path d='M0 0L10 0L10 10z' {attr}/></svg>");
            assert!(render(s.as_bytes(), None).is_none());
        }
    }
    #[test]
    fn curves_relative_coordinates_and_evenodd() {
        let s=br#"<svg width="20" height="20" xmlns="http://www.w3.org/2000/svg"><path d="M1 1h18v18h-18z M4 4 q5 8 10 0 c0 1 1 1 1 2z" fill="red" fill-rule="evenodd" fill-opacity="0.5"/></svg>"#;
        assert!(render(s, None).is_some());
    }
    #[test]
    fn bounded_adversarial_path_census_and_preview() {
        let path = format!("M0 0 {}z", "L20 20 L0 20 L20 0 ".repeat(30));
        let xml=format!("<svg width='256' height='256' viewBox='0 0 20 20' xmlns='http://www.w3.org/2000/svg'><path d='{path}' fill='red'/></svg>");
        let start = std::time::Instant::now();
        assert!(render(xml.as_bytes(), None).is_some());
        eprintln!("svg bounded crossing path: {:?}", start.elapsed());
        let over=format!("<svg width='10' height='10' xmlns='http://www.w3.org/2000/svg'><path d='M0 0 {}z'/></svg>","L1 1 ".repeat(513));
        assert!(render(over.as_bytes(), None).is_none());
        if std::env::var_os("COBALT_SVG_EVIDENCE").is_some() {
            let r = render(TRI, Some((100, 100))).unwrap();
            let rgb = r
                .rgba
                .chunks_exact(4)
                .flat_map(|p| {
                    let a = u32::from(p[3]);
                    [0, 1, 2].map(|i| {
                        u8::try_from((u32::from(p[i]) * a + 255 * (255 - a) + 127) / 255).unwrap()
                    })
                })
                .collect::<Vec<_>>();
            let png = kobo_image::encode_png_rgb(r.width, r.height, &rgb).unwrap();
            std::fs::write("/tmp/svg-subset-triangle.png", png).unwrap();
        }
    }
}
