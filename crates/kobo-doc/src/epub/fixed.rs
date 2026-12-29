//! Keep an authored canvas as a single plate. Emit static SVG, leaving
//! rasterisation to the same bounded, on-demand path as other illustrations.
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

impl Plates {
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
            .saturating_sub(self.used)
            .min(MAX_ONE_IMAGE_BYTES);
        let drawing = if fixed {
            canvas(archive, &directory_of(path), xml, styles, budget)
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

#[derive(Clone, Copy)]
struct Frame {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    size: f32,
    center: bool,
    weight: u16,
    hidden: bool,
    positioned: bool,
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
            center: false,
            weight: 400,
            hidden: false,
            positioned: false,
        }
    }

    fn child(mut self, css: &str) -> Self {
        let (width, height) = (self.width, self.height);
        let origin = (self.x, self.y);
        self.positioned = false;
        for (prop, value) in css.split(';').filter_map(|d| d.split_once(':')) {
            let value = value.trim();
            match prop.trim() {
                "left" => self.x = origin.0 + length(value, width).unwrap_or_default(),
                "position" => self.positioned = matches!(value, "absolute" | "fixed"),
                "top" => {
                    self.y = origin.1 + length(value, height).unwrap_or_default();
                    self.positioned = true;
                }
                "width" => self.width = length(value, width).unwrap_or(width),
                "height" => self.height = length(value, height).unwrap_or(height),
                "font-size" => {
                    self.size = length(value, self.size)
                        .unwrap_or(self.size)
                        .clamp(1., 512.);
                }
                "text-align" => self.center = value == "center",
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
        self
    }

    fn background(self, css: &str, svg: &mut String) {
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

    fn stripes(self, svg: &mut String, spec: &str, dx: f32, dy: f32) {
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

    fn text(self, svg: &mut String, text: &str, line: &mut f32, budget: usize) {
        let text = decode_entities(text.trim());
        let (x, anchor) = if self.center {
            (self.x + self.width / 2., "middle")
        } else {
            (self.x, "start")
        };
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
                r#"<text x="{x}" y="{y}" font-size="{size}" font-weight="{weight}" text-anchor="{anchor}">{}</text>"#,
                escape(row)
            );
            *line += size * 1.25;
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
fn picture(
    archive: &Archive<'_>,
    base: &str,
    tag: &str,
    frame: Frame,
    svg: &mut String,
    budget: usize,
) -> Option<()> {
    let source = ["src", "href", "xlink:href"]
        .iter()
        .find_map(|key| attribute(tag, key))?;
    let data = archive
        .read(&resolve(base, &decode_entities(source)))
        .ok()?;
    if data.len().saturating_mul(4) / 3 > budget.saturating_sub(svg.len()) {
        return None;
    }
    let mime = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if data.starts_with(&[255, 216]) {
        "jpeg"
    } else {
        return None;
    };
    let dim = |key, axis| attribute(tag, key).and_then(|v| length(v, axis));
    let x = frame.x + dim("x", frame.width).unwrap_or_default();
    let y = frame.y + dim("y", frame.height).unwrap_or_default();
    let w = dim("width", frame.width).unwrap_or(frame.width);
    let h = dim("height", frame.height).unwrap_or(frame.height);
    let _ = write!(
        svg,
        r#"<image x="{x}" y="{y}" width="{w}" height="{h}" xlink:href="data:image/{mime};base64,"#
    );
    STANDARD.encode_string(data, svg);
    svg.push_str("\"/>");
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

fn canvas(
    archive: &Archive<'_>,
    base: &str,
    xml: &str,
    styles: &html::BookStyles,
    budget: usize,
) -> Option<Vec<u8>> {
    if budget < 128 {
        return None;
    }
    // Preserve native paths, transforms and text in standalone SVG pages.
    if !xml.contains("<body") {
        let drawing = &xml[xml.find("<svg")?..];
        return (drawing.len() <= budget).then(|| drawing.as_bytes().to_vec());
    }
    let (width, height) = viewport(xml);
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 {width} {height}">"#
    );
    let start = svg.len();
    let root = Frame::root(width, height);
    let mut stack = Vec::<(String, Frame, f32)>::new();
    let mut ancestors = Vec::new();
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
                if closing {
                    vector_depth -= 1;
                } else {
                    vector_depth += 1;
                }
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
                    if let Some((_, _, line)) = stack.last_mut() {
                        if !frame.positioned {
                            *line = used;
                        }
                    }
                }
            }
            return;
        }
        let (_, parent, line) = stack.last().cloned().unwrap_or((String::new(), root, 0.));
        let (css, scope) = styles.element_css(name, tag, &ancestors);
        let mut frame = parent.child(&css);
        if !css.contains("width") {
            frame.width = (parent.width - (frame.x - parent.x)).max(1.);
        }
        frame.hidden |= matches!(name, "style" | "script" | "title" | "desc");
        if !frame.hidden && css.contains("background") {
            frame.background(&css, &mut svg);
        }
        if matches!(name, "img" | "image") {
            if !frame.hidden && images < 32 {
                images += 1;
                picture(archive, base, tag, frame, &mut svg, budget);
            }
        } else if stack.len() < 64 {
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
