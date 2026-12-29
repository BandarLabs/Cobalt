//! Keep an authored canvas as a single plate. Emit static SVG, leaving
//! rasterisation to the same bounded, on-demand path as other illustrations.
mod geometry;

use super::{
    directory_of, escape, for_each_element, resolve, Archive, MAX_IMAGE_BYTES, MAX_ONE_IMAGE_BYTES,
};
use crate::{html, Block, Document};
use base64::{engine::general_purpose::STANDARD, Engine};
use kobo_html::{attribute, decode_entities};
use std::collections::BTreeMap;
use std::fmt::Write as _;

pub(super) fn override_layout(properties: &str) -> Option<bool> {
    properties
        .split_whitespace()
        .find_map(|property| match property {
            "rendition:layout-pre-paginated" => Some(true),
            "rendition:layout-reflowable" => Some(false),
            _ => None,
        })
}

#[derive(Default)]
pub(super) struct Plates {
    pub images: BTreeMap<String, Vec<u8>>,
    pub art: Art,
    next: usize,
    used: usize,
}

fn intentional_blank(source: &str) -> bool {
    let mut blank = false;
    for_each_element(source, |name, tag, closing, text| {
        if closing && name == "title" && text.trim().eq_ignore_ascii_case("blank page") {
            blank = true;
        }
        if !closing && matches!(name, "body" | "section" | "div" | "main") {
            blank |= ["class", "epub:type", "id"]
                .iter()
                .filter_map(|key| attribute(tag, key))
                .flat_map(str::split_whitespace)
                .any(|token| matches!(token, "blank" | "blank-page" | "blankpage"));
        }
    });
    blank
}

pub(super) fn bitmap(media_type: &str) -> bool {
    matches!(
        media_type,
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    )
}

impl Plates {
    // A bitmap spine item is the page itself. Following its fallback can
    // otherwise repeat the same navigation document for every page.
    pub(super) fn raster(&mut self, bytes: Vec<u8>) -> Document {
        let key = format!("{}{}", super::FIXED_PREFIX, self.next);
        self.next += 1;
        let truncated = bytes.is_empty()
            || bytes.len() > MAX_ONE_IMAGE_BYTES
            || self.used + self.art.bytes + bytes.len() > MAX_IMAGE_BYTES;
        if !truncated {
            self.used += bytes.len();
            self.images.insert(key.clone(), bytes);
        }
        Document {
            truncated,
            blocks: vec![Block::Picture {
                name: format!("/{key}"),
                alt: "Page image".into(),
                illustration: true,
            }],
            ..Document::default()
        }
    }

    pub(super) fn parse(
        &mut self,
        archive: &Archive<'_>,
        path: &str,
        xml: &str,
        styles: &html::BookStyles,
        fixed: bool,
        pictures: usize,
    ) -> Document {
        let (mut part, _) = html::parse_styled(xml, styles, html::Allowance { pictures });
        if !fixed && (!part.blocks.is_empty() || !intentional_blank(xml)) {
            return part;
        }
        let key = format!("{}{}", super::FIXED_PREFIX, self.next);
        self.next += 1;
        let mut alt: String = part
            .blocks
            .iter()
            .filter_map(Block::text)
            .flat_map(|s| s.chars().chain([' ']))
            .take(101)
            .collect();
        if alt.chars().count() > 100 {
            alt = alt.chars().take(99).chain(['…']).collect();
        } else {
            alt.pop();
        }
        let budget = MAX_IMAGE_BYTES
            .saturating_sub(self.used + self.art.bytes)
            .min(MAX_ONE_IMAGE_BYTES);
        let drawing = if fixed {
            {
                self.art.limit = MAX_IMAGE_BYTES.saturating_sub(self.used);
                let drawing = canvas(
                    archive,
                    &directory_of(path),
                    xml,
                    styles,
                    budget,
                    &mut self.art,
                );
                drawing.filter(|v| v.len() + self.art.bytes <= self.art.limit)
            }
        } else {
            None
        };
        if let Some(bytes) = drawing {
            self.used += bytes.len();
            self.images.insert(key.clone(), bytes);
        } else if fixed && (!part.blocks.is_empty() || xml.contains("<svg")) {
            if alt.is_empty() {
                "Page image unavailable".clone_into(&mut alt);
            }
            part.truncated = true;
        }
        // All fragments of a fixed page share the same physical destination.
        for at in part.anchors.values_mut() {
            *at = 0;
        }
        Document {
            anchors: part.anchors,
            truncated: part.truncated,
            blocks: vec![Block::Picture {
                name: format!("/{key}"),
                alt,
                illustration: true,
            }],
            ..Document::default()
        }
    }
}

fn viewport(xml: &str) -> (f32, f32) {
    let mut size = (768., 1024.);
    for_each_element(xml, |name, tag, closing, _| {
        if closing
            || name != "meta"
            || !attribute(tag, "name").is_some_and(|s| s.eq_ignore_ascii_case("viewport"))
        {
            return;
        }
        for pair in attribute(tag, "content")
            .unwrap_or_default()
            .split([',', ';'])
        {
            if let Some((key, value)) = pair.split_once('=') {
                // The viewport grammar consumes the numeric prefix even when
                // a producer appends a length unit.
                if let Ok(n) = value
                    .trim()
                    .trim_end_matches(|c: char| c.is_ascii_alphabetic())
                    .parse::<f32>()
                {
                    if (1.0..=32768.).contains(&n) {
                        match key.trim() {
                            "width" => size.0 = n,
                            "height" => size.1 = n,
                            _ => {}
                        }
                    }
                }
            }
        }
    });
    size
}

fn length(value: &str, basis: f32) -> Option<f32> {
    let value = value.trim();
    let n = if let Some(percent) = value.strip_suffix('%') {
        basis * percent.parse::<f32>().ok()? / 100.
    } else {
        value.trim_end_matches("px").parse().ok()?
    };
    (-32768.0..=32768.).contains(&n).then_some(n)
}

#[derive(Clone)]
struct Frame {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    size: f32,
    anchor: &'static str,
    family: String,
    fill: String,
    slant: &'static str,
    vertical: Option<bool>,
    leading: f32,
    weight: u16,
    hidden: bool,
    positioned: bool,
    padding: [f32; 4],
    transform: String,
    z: i32,
}

fn paint(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 48
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "#,.%() ".contains(c))
        && !value.contains("url")
}

impl Frame {
    fn root(width: f32, height: f32) -> Self {
        Self {
            x: 0.,
            y: 0.,
            width,
            height,
            size: 16.,
            anchor: "start",
            family: String::new(),
            fill: String::new(),
            slant: "normal",
            vertical: None,
            leading: 1.25,
            weight: 400,
            hidden: false,
            positioned: false,
            padding: [0.; 4],
            transform: String::new(),
            z: 0,
        }
    }

    fn child(mut self, css: &str, view: (f32, f32)) -> Self {
        self.positioned = false;
        for (prop, value) in css.split(';').filter_map(|d| d.split_once(':')) {
            let value = value.trim();
            match prop.trim() {
                "position" => {
                    self.positioned = matches!(value, "absolute" | "fixed");
                    if value == "fixed" {
                        self.x = 0.;
                        self.y = 0.;
                        (self.width, self.height) = view;
                    }
                }
                "font-size" => {
                    self.size = length(value, self.size)
                        .unwrap_or(self.size)
                        .clamp(1., 512.);
                }
                "text-align" => {
                    self.anchor = match value {
                        "center" => "middle",
                        "right" | "end" => "end",
                        _ => "start",
                    }
                }
                "font-family" if value.len() <= 128 => {
                    self.family = escape(value.trim_matches(['\'', '"']));
                }
                "font-style" => {
                    self.slant = match value {
                        "italic" | "oblique" => "italic",
                        _ => "normal",
                    }
                }
                "color" if paint(value) => value.clone_into(&mut self.fill),
                "line-height" => {
                    if let Some(n) = length(value, 1.).filter(|n| (0.7..=4.).contains(n)) {
                        self.leading = n;
                    }
                }
                "writing-mode" | "-epub-writing-mode" | "-webkit-writing-mode" => {
                    self.vertical = match value {
                        "vertical-rl" => Some(true),
                        "vertical-lr" => Some(false),
                        _ => None,
                    }
                }
                "font-weight" => {
                    self.weight = match value {
                        "bold" => 700,
                        "normal" => 400,
                        _ => value.parse().unwrap_or(self.weight),
                    }
                }
                "display" => self.hidden |= value == "none",
                _ => {}
            }
        }
        self.place(css, view);
        self
    }

    fn background(&self, css: &str, svg: &mut String) {
        let mut color = None;
        let mut layers = None;
        let mut tile = None;
        for (key, value) in css.split(';').filter_map(|d| d.split_once(':')) {
            match key.trim() {
                "background-color" | "background" => color = Some(value.trim()),
                "background-image" => layers = Some(value.trim()),
                "background-size" => tile = Some(value.trim()),
                _ => {}
            }
        }
        let (x, y, w, h) = (self.x, self.y, self.width, self.height);
        if let Some(c) = color.filter(|c| paint(c)) {
            let _ = write!(
                svg,
                r#"<rect x="{x}" y="{y}" width="{w}" height="{h}" fill="{c}"/>"#
            );
        }
        // Tiled hard-stop gradients (ruled or grid paper). Expand into
        // bounded paths, never a recursively referenced SVG pattern.
        if let (Some(layers), Some(size)) = (layers, tile) {
            let mut dimensions = size.split_whitespace();
            let dx = dimensions
                .next()
                .and_then(|v| length(v, w))
                .unwrap_or_default();
            let dy = dimensions.next().and_then(|v| length(v, h)).unwrap_or(dx);
            for layer in layers.split("linear-gradient(").skip(1).take(4) {
                if let Some((spec, _)) = layer.split_once(')') {
                    self.stripes(svg, spec, dx, dy);
                }
            }
        }
    }

    fn stripes(&self, svg: &mut String, spec: &str, dx: f32, dy: f32) {
        let horizontal = spec.strip_prefix("to right,");
        let Some((ink, clear)) = horizontal.unwrap_or(spec).split_once(',') else {
            return;
        };
        let Some((color, stop)) = ink.trim().split_once(' ') else {
            return;
        };
        if !paint(color) || clear.trim().strip_prefix("transparent ") != Some(stop) {
            return;
        }
        let (period, span) = if horizontal.is_some() {
            (dx, self.width)
        } else {
            (dy, self.height)
        };
        let Some(thickness) = length(stop, period) else {
            return;
        };
        if thickness <= 0. || period < thickness || span / period > 512. {
            return;
        }
        let mut offset = 0.;
        let _ = write!(
            svg,
            r#"<path stroke="{color}" stroke-width="{thickness}" d=""#
        );
        while offset < span {
            if horizontal.is_some() {
                let _ = write!(svg, "M{} {}v{} ", self.x + offset, self.y, self.height);
            } else {
                let _ = write!(svg, "M{} {}h{} ", self.x, self.y + offset, self.width);
            }
            offset += period;
        }
        svg.push_str("\"/>");
    }

    // Keep ideographs upright in explicitly vertical fixed text boxes.
    fn column(
        &self,
        svg: &mut String,
        text: &str,
        line: &mut f32,
        budget: usize,
        rtl: bool,
        attrs: &str,
    ) {
        let size = self.size;
        let weight = self.weight;
        let mut y = self.y + size;
        for glyph in text.chars() {
            if y > self.y + self.height {
                *line += size * self.leading;
                y = self.y + size;
            }
            if *line >= self.width || svg.len() >= budget {
                break;
            }
            let x = self.x
                + if rtl {
                    self.width - *line - size / 2.
                } else {
                    *line + size / 2.
                };
            let _ = write!(
                svg,
                r#"<text x="{x}" y="{y}" text-anchor="middle" font-size="{size}" font-weight="{weight}"{attrs}>{}</text>"#,
                escape(&glyph.to_string())
            );
            y += size;
        }
        *line += size * self.leading;
    }

    fn text(&self, svg: &mut String, text: &str, line: &mut f32, budget: usize) {
        let text = decode_entities(text.trim());
        let anchor = self.anchor;
        let x = self.x
            + match anchor {
                "middle" => self.width / 2.,
                "end" => self.width,
                _ => 0.,
            };
        let mut attrs = String::new();
        if !self.family.is_empty() {
            let _ = write!(attrs, r#" font-family="{}""#, self.family);
        }
        if !self.fill.is_empty() {
            let _ = write!(attrs, r#" fill="{}""#, self.fill);
        }
        if self.slant != "normal" {
            attrs.push_str(r#" font-style="italic""#);
        }
        if let Some(rtl) = self.vertical {
            self.column(svg, &text, line, budget, rtl, &attrs);
            return;
        }
        let weight = self.weight;
        let size = self.size;
        let mut row = String::new();
        let mut advance = 0.;
        let mut emit = |row: &str| {
            let y = self.y + *line + size;
            if y > self.y + self.height + size || svg.len() >= budget {
                return;
            }
            let _ = write!(
                svg,
                r#"<text x="{x}" y="{y}" font-size="{size}" font-weight="{weight}" text-anchor="{anchor}"{attrs}>{}</text>"#,
                escape(row)
            );
            *line += size * self.leading;
        };
        for word in text.split_whitespace() {
            let span = word
                .chars()
                .map(|c| if c.is_ascii() { size * 0.55 } else { size })
                .sum::<f32>();
            if !row.is_empty() && advance + span > self.width {
                emit(&row);
                row.clear();
                advance = 0.;
            }
            if !row.is_empty() {
                row.push(' ');
            }
            row.push_str(word);
            advance += span + size * 0.25;
        }
        if !row.is_empty() {
            emit(&row);
        }
    }
}

// Only archive-local raster assets enter the generated page. The vector
// renderer has no filesystem or network resolver.
fn image_uri(archive: &Archive<'_>, base: &str, source: &str, budget: usize) -> Option<String> {
    if source.is_empty() || source.starts_with("data:") || budget < 64 {
        return None;
    }
    let data = archive
        .read(&resolve(base, &decode_entities(source)))
        .ok()?;
    if data.len().saturating_mul(4) / 3 > budget {
        return None;
    }
    let mime = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if data.starts_with(&[255, 216]) {
        "jpeg"
    } else {
        return None;
    };
    let mut uri = format!("data:image/{mime};base64,");
    STANDARD.encode_string(data, &mut uri);
    Some(uri)
}

// A picture book often uses the same paper texture, frame or ornament on
// dozens of pages. Store its compressed bytes once, without a base64 copy
// in every drawing. Only package members can enter this map.
#[derive(Default)]
pub(super) struct Art {
    pub layers: BTreeMap<String, std::sync::Arc<Vec<u8>>>,
    keys: BTreeMap<String, String>,
    bytes: usize,
    limit: usize,
}
impl Art {
    fn backdrop(
        &mut self,
        archive: &Archive<'_>,
        base: &str,
        css: &str,
        frame: &Frame,
        svg: &mut String,
        images: &mut usize,
    ) {
        if *images < 32 {
            if let Some(source) = background_url(css) {
                if let Some(key) = self.reference(archive, base, source, svg.len()) {
                    *images += 1;
                    let (x, y, w, h) = (frame.x, frame.y, frame.width, frame.height);
                    let fit = if css.contains("cover") {
                        "xMidYMid slice"
                    } else {
                        "xMidYMid meet"
                    };
                    let _ = write!(
                        svg,
                        r#"<image x="{x}" y="{y}" width="{w}" height="{h}" preserveAspectRatio="{fit}" xlink:href="{key}"/>"#
                    );
                }
            }
        }
    }

    fn reference(
        &mut self,
        archive: &Archive<'_>,
        base: &str,
        source: &str,
        occupied: usize,
    ) -> Option<String> {
        if source.is_empty() || source.contains(':') || source.starts_with("//") {
            return None;
        }
        let path = resolve(base, &decode_entities(source));
        if let Some(key) = self.keys.get(&path) {
            return Some(key.clone());
        }
        if self.keys.len() >= 512 {
            return None;
        }
        let data = archive.read(&path).ok()?;
        if data.len() > MAX_ONE_IMAGE_BYTES
            || data.len() + self.bytes + occupied > self.limit
            || !(data.starts_with(b"\x89PNG\r\n\x1a\n") || data.starts_with(&[255, 216]))
        {
            return None;
        }
        let key = format!("epub-art-{}", self.keys.len());
        self.keys.insert(path, key.clone());
        self.bytes += data.len();
        self.layers.insert(key.clone(), std::sync::Arc::new(data));
        Some(key)
    }
}

fn picture(
    archive: &Archive<'_>,
    base: &str,
    tag: &str,
    frame: &Frame,
    svg: &mut String,
    art: &mut Art,
) -> Option<()> {
    let source = ["src", "href", "xlink:href"]
        .iter()
        .find_map(|key| attribute(tag, key))?;
    let uri = art.reference(archive, base, source, svg.len())?;
    let dim = |key, axis| attribute(tag, key).and_then(|v| length(v, axis));
    let x = frame.x + dim("x", frame.width).unwrap_or_default();
    let y = frame.y + dim("y", frame.height).unwrap_or_default();
    let w = dim("width", frame.width).unwrap_or(frame.width);
    let h = dim("height", frame.height).unwrap_or(frame.height);
    let _ = write!(
        svg,
        r#"<image x="{x}" y="{y}" width="{w}" height="{h}" xlink:href="{uri}"/>"#
    );
    Some(())
}

// The scanner produces two events for <path/>. Preserve the tag once,
// leaving transforms and text to the bounded static vector renderer.
fn copy_vector(svg: &mut String, tag: &str, text: &str, closing: bool, budget: usize) {
    if closing && tag.ends_with('/') {
        return;
    }
    if text.len() + tag.len() + 2 > budget.saturating_sub(svg.len()) {
        return;
    }
    svg.push_str(text);
    let _ = write!(svg, "<{tag}>");
}

// Fixed editions often wrap a single full-page SVG in an XHTML div.
// Keep its own coordinate system, but never discard surrounding prose.
fn whole_svg(xml: &str) -> Option<&str> {
    let start = xml.find("<svg")?;
    let end = xml[start..].find("</svg>")? + start + 6;
    if let Some((_, body)) = xml[..start].split_once("<body") {
        let (_, before) = body.split_once('>')?;
        let after = xml[end..]
            .split_once("</body>")
            .map_or("", |(tail, _)| tail);
        let wrappers = |s: &str| {
            s.split('<').all(|piece| {
                piece.trim().is_empty()
                    || piece.split_once('>').is_some_and(|(tag, tail)| {
                        tail.trim().is_empty()
                            && matches!(
                                tag.trim_start_matches('/').split_whitespace().next(),
                                Some("div" | "main" | "section")
                            )
                    })
            })
        };
        if !wrappers(before) || !wrappers(after) {
            return None;
        }
    }
    Some(&xml[start..end])
}

// Resolve only local raster references. Convert the book's class rules to
// presentation styles before handing the page to the static SVG renderer,
// which deliberately has neither a stylesheet loader nor a file resolver.
fn native_svg(
    archive: &Archive<'_>,
    base: &str,
    drawing: &str,
    styles: &html::BookStyles,
    budget: usize,
) -> Option<Vec<u8>> {
    if drawing.len() > budget {
        return None;
    }
    let mut svg = String::new();
    let mut images = 0;
    let mut filters = 0usize;
    for_each_element(drawing, |name, tag, closing, text| {
        // A filter may require an unbounded intermediate surface. Retain
        // the underlying paths without the effect.
        if name == "filter" {
            filters = if closing {
                filters.saturating_sub(1)
            } else {
                filters + 1
            };
            return;
        }
        if filters > 0 {
            return;
        }
        if svg.len() > budget || name == "style" || (closing && tag.ends_with('/')) {
            return;
        }
        if !closing && name == "image" && images < 32 {
            images += 1;
            if let Some(src) = attribute(tag, "xlink:href").or_else(|| attribute(tag, "href")) {
                if let Some(uri) = image_uri(archive, base, src, budget.saturating_sub(svg.len())) {
                    let tag = tag.replacen(src, &uri, 1);
                    copy_vector(&mut svg, &tag, text, false, budget);
                    return;
                }
            }
        }
        if !closing && attribute(tag, "class").is_some() && attribute(tag, "style").is_none() {
            let css = styles.element_css(name, tag, &[]).0;
            let mut style = String::new();
            for (key, value) in css.split(';').filter_map(|p| p.split_once(':')) {
                let key = key.trim();
                if matches!(
                    key,
                    "fill"
                        | "stroke"
                        | "stroke-width"
                        | "font-size"
                        | "font-family"
                        | "font-weight"
                        | "font-style"
                        | "letter-spacing"
                        | "word-spacing"
                        | "text-anchor"
                        | "opacity"
                ) {
                    let _ = write!(style, "{key}:{};", escape(value.trim()));
                }
            }
            if !style.is_empty() {
                let end = if tag.ends_with('/') { "/" } else { "" };
                let tag = format!(r#"{} style="{style}"{end}"#, tag.trim_end_matches('/'));
                copy_vector(&mut svg, &tag, text, false, budget);
                return;
            }
        }
        copy_vector(&mut svg, tag, text, closing, budget);
    });
    (svg.ends_with("</svg>") && svg.len() <= budget).then(|| svg.into_bytes())
}

fn background_url(css: &str) -> Option<&str> {
    let (_, value) = css
        .split(';')
        .filter_map(|d| d.split_once(':'))
        .filter(|(k, _)| matches!(k.trim(), "background-image" | "background"))
        .next_back()?;
    let (_, url) = value.split_once("url(")?;
    Some(url.split_once(')')?.0.trim().trim_matches(['\'', '"']))
}

/// Reorder complete sibling subtrees, including images, without ever
/// copying the parent background or changing the child flow positions.
#[derive(Default)]
struct Layer {
    start: usize,
    children: Vec<(i32, usize, usize)>,
}

impl Layer {
    fn finish(mut self, svg: &mut String, frame: &Frame, parent: Option<&mut Self>) {
        if self.children.windows(2).any(|p| p[0].0 > p[1].0) {
            let first = self.children[0].1;
            let mut cursor = first;
            let mut out = String::new();
            // Text interspersed with elements stays in source order.
            if self.children.iter().all(|&(_, from, to)| {
                let adjacent = from == cursor;
                cursor = to;
                adjacent
            }) {
                self.children.sort_by_key(|c| c.0);
                for (_, from, to) in self.children {
                    out.push_str(&svg[from..to]);
                }
                svg.replace_range(first..cursor, &out);
            }
        }
        if !frame.transform.is_empty() && !frame.hidden {
            svg.push_str("</g>");
        }
        if let Some(parent) = parent.filter(|_| svg.len() > self.start) {
            parent.children.push((frame.z, self.start, svg.len()));
        }
    }
}

// Text, layers and the ancestor stack must advance together in the scanner.
#[allow(clippy::too_many_lines)]
fn canvas(
    archive: &Archive<'_>,
    base: &str,
    xml: &str,
    styles: &html::BookStyles,
    budget: usize,
    art: &mut Art,
) -> Option<Vec<u8>> {
    if budget < 128 {
        return None;
    }
    if let Some(drawing) = whole_svg(xml) {
        return native_svg(archive, base, drawing, styles, budget);
    }
    let (width, height) = viewport(xml);
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 {width} {height}">"#
    );
    let start = svg.len();
    let root = Frame::root(width, height);
    let mut stack = Vec::<(String, Frame, f32)>::new();
    let mut ancestors = Vec::new();
    let mut layers = Vec::<Layer>::new();
    let mut images = 0;
    let mut vector_depth = 0usize;
    let inline_vectors = !xml.contains("<image");
    for_each_element(xml, |name, tag, closing, text| {
        if svg.len() > budget {
            return;
        }
        if vector_depth > 0 {
            if stack.last().is_some_and(|(_, f, _)| !f.hidden) {
                copy_vector(&mut svg, tag, text, closing, budget);
            }
            if name == "svg" {
                vector_depth = if closing {
                    vector_depth - 1
                } else {
                    vector_depth + 1
                };
            }
            return;
        }
        if let Some((_, frame, line)) = stack.last_mut() {
            if !frame.hidden && !text.trim().is_empty() {
                frame.text(&mut svg, text, line, budget);
            }
        } else if name != "body" {
            return;
        }
        if name == "svg" && !closing && inline_vectors {
            if !stack.last().is_some_and(|(_, f, _)| f.hidden) {
                let _ = write!(svg, "<{tag}>");
            }
            vector_depth = 1;
            return;
        }
        if closing {
            if stack.last().is_some_and(|(key, _, _)| key == name) {
                ancestors.pop();
                if let Some((_, frame, used)) = stack.pop() {
                    if let Some(layer) = layers.pop() {
                        layer.finish(&mut svg, &frame, layers.last_mut());
                    }
                    if let Some((_, _, line)) = stack.last_mut() {
                        if !frame.positioned {
                            *line = used;
                        }
                    }
                }
            }
            return;
        }
        let (_, parent, line) = stack
            .last()
            .cloned()
            .unwrap_or_else(|| (String::new(), root.clone(), 0.));
        let (css, scope) = styles.element_css(name, tag, &ancestors);
        if stack.len() >= 64 {
            return;
        }
        let layer = Layer {
            start: svg.len(),
            ..Layer::default()
        };
        let mut frame = parent.child(&css, (width, height));
        frame.hidden |= matches!(name, "style" | "script" | "title" | "desc");
        if !frame.hidden && !frame.transform.is_empty() {
            let _ = write!(svg, r#"<g transform="{}">"#, frame.transform);
        }
        if !frame.hidden && css.contains("background") {
            frame.background(&css, &mut svg);
            art.backdrop(archive, base, &css, &frame, &mut svg, &mut images);
        }
        frame.inset();
        if matches!(name, "img" | "image") {
            if !frame.hidden && images < 32 {
                images += 1;
                picture(archive, base, tag, &frame, &mut svg, art);
            }
            layer.finish(&mut svg, &frame, layers.last_mut());
        } else {
            layers.push(layer);
            let cursor = if frame.positioned { 0. } else { line };
            ancestors.push(scope);
            stack.push((name.to_owned(), frame, cursor));
        }
    });
    if svg.len() == start || svg.len() + 6 > budget {
        return None;
    }
    svg.push_str("</svg>");
    Some(svg.into_bytes())
}
