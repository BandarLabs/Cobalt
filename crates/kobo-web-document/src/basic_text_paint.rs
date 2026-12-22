//! Best-effort text paint with sourced runs and a shared line baseline.

use crate::computed_style::{Direction, TextAlign};
use crate::css_text_page::FontProvider;
use crate::display_list::{Command, Rect, Rgb, Source};
use crate::inline_lines::GlyphBitmap;

pub(crate) enum Decoration {
    Background((u32, u32, u32)),
    Empty(Box<EmptyInline>),
    Cloned(Box<Fragment>),
}

/// An empty inline contributes its padding and borders to the line even
/// though it has no glyphs. Only these uncommon runs allocate edge data.
#[derive(Clone)]
pub(crate) struct EmptyInline {
    pub width: u32,
    top: u32,
    bottom: u32,
    border: [u32; 4],
    colors: [Option<u32>; 4],
    background: Option<u32>,
}

impl EmptyInline {
    pub fn new(style: &crate::computed_style::Computed) -> Self {
        use crate::computed_style::BorderColor;
        Self {
            width: style.padding_left.saturating_add(style.padding_right),
            top: style.padding_top,
            bottom: style.padding_bottom,
            border: style.decor.used_border(),
            colors: style.decor.border_color.map(|color| match color {
                BorderColor::CurrentColor => Some(style.color),
                BorderColor::Opaque(rgb) => Some(rgb),
                BorderColor::Transparent => None,
            }),
            background: style.used_background_color(),
        }
    }
    fn paint(
        &self,
        commands: &mut Vec<Command>,
        node: Option<usize>,
        x: i64,
        y: i64,
        line_height: u32,
    ) -> Result<(), &'static str> {
        let y = y - i64::from(self.top);
        let w = self.width;
        let h = line_height
            .saturating_add(self.top)
            .saturating_add(self.bottom);
        let mut fill = |dx: u32,
                        dy: u32,
                        width: u32,
                        height: u32,
                        color: Option<u32>|
         -> Result<(), &'static str> {
            if let Some(c) = color.filter(|_| width > 0 && height > 0) {
                commands.push(Command::Fill {
                    rect: Rect {
                        x: i32::try_from(x + i64::from(dx)).map_err(|_| "inline-x")?,
                        y: i32::try_from(y + i64::from(dy)).map_err(|_| "inline-y")?,
                        width,
                        height,
                    },
                    color: crate::basic_page::rgb(c),
                    source: Source {
                        node,
                        action: None,
                        text_range: None,
                    },
                });
            }
            Ok(())
        };
        let [top, right, bottom, left] = self.border;
        fill(0, 0, w, h, self.background)?;
        fill(0, 0, w, top, self.colors[0])?;
        fill(0, h.saturating_sub(bottom), w, bottom, self.colors[2])?;
        fill(0, 0, left, h, self.colors[3])?;
        fill(w.saturating_sub(right), 0, right, h, self.colors[1])
    }
}

pub(crate) struct Fragment {
    edges: EmptyInline,
    operator: Option<(i16, Option<u32>, bool)>,
    left: u32,
    before: u32,
    after: u32,
}

pub(crate) fn cloned_run(style: &crate::computed_style::Computed) -> Decoration {
    use crate::computed_style::Margin;
    let margin = |v| match v {
        Margin::Px(n) => u32::try_from(n).unwrap_or(0),
        _ => 0,
    };
    let mut edges = EmptyInline::new(style);
    let operator = style
        .page
        .operator_shift
        .map(|shift| (shift, edges.background.take(), style.positioned.hidden));
    Decoration::Cloned(Box::new(Fragment {
        edges,
        operator,
        left: style.padding_left,
        before: margin(style.margin_left).saturating_add(style.padding_left),
        after: margin(style.margin_right).saturating_add(style.padding_right),
    }))
}

// A single logical run can occupy disjoint regions after bidi reordering.
// Shift a visual fragment as a unit, preserving the original source order
// for shaping, hit testing and selection. Allocate only on decorated lines.
fn clone_fragments(
    lines: &mut crate::inline_lines::Lines,
    runs: &[Run],
    widths: &mut [u32],
) -> Vec<(usize, usize, u32, u32)> {
    let mut fragments = Vec::new();
    if !runs
        .iter()
        .any(|r| matches!(r.8, Some(Decoration::Cloned(_))))
    {
        return fragments;
    }
    let mut start = 0;
    while start < lines.glyphs.len() {
        let line = lines.glyphs[start].line as usize;
        let mut end = start + 1;
        while end < lines.glyphs.len() && lines.glyphs[end].line as usize == line {
            end += 1;
        }
        let glyphs = &mut lines.glyphs[start..end];
        start = end;
        if !glyphs
            .iter()
            .any(|g| matches!(runs[g.leaf].8, Some(Decoration::Cloned(_))))
        {
            continue;
        }
        let mut order: Vec<_> = (0..glyphs.len())
            .filter(|&i| !bidi_control(glyphs[i].character))
            .collect();
        order.sort_by_key(|&i| glyphs[i].x);
        let mut extra = 0u32;
        let mut rest = order.as_slice();
        while let Some(&index) = rest.first() {
            let leaf = glyphs[index].leaf;
            let length = rest
                .iter()
                .take_while(|&&id| glyphs[id].leaf == leaf)
                .count();
            let (indices, remaining) = rest.split_at(length);
            rest = remaining;
            let first = glyphs[indices[0]];
            let decor = match &runs[first.leaf].8 {
                Some(Decoration::Cloned(f)) => Some(f),
                _ => None,
            };
            if let Some(f) = decor {
                extra = extra.saturating_add(f.before);
            }
            let left = first.x.saturating_add(extra);
            let mut right = left;
            for &i in indices {
                let g = &mut glyphs[i];
                g.x = g.x.saturating_add(extra);
                right = right.max(g.x.saturating_add(g.advance));
            }
            if let Some(f) = decor {
                fragments.push((line, first.leaf, left.saturating_sub(f.left), right - left));
                extra = extra.saturating_add(f.after);
            }
        }
        widths[line] = widths[line].saturating_add(extra);
    }
    fragments
}

/// Intrinsic line measurement must reserve the same edges as the visual
/// paint pass. Only a decorated inline needs the extra bidi pass here.
pub(crate) fn decorated_width<F: FontProvider>(
    runs: &[Run],
    font: &F,
    style: &crate::computed_style::Computed,
) -> Option<u32> {
    if !runs
        .iter()
        .any(|r| matches!(r.8, Some(Decoration::Cloned(_))))
    {
        return None;
    }
    let refs: Vec<_> = runs.iter().map(|r| (r.0.as_str(), r.1)).collect();
    let scopes: Vec<_> = runs.iter().map(|r| r.7.as_slice()).collect();
    let mut lines = crate::basic_text::place(&refs, 1 << 24, style.white_space_pre, |c, leaf| {
        let r = &runs[leaf];
        let size = if r.3 == 0 { style.font_size } else { r.3 };
        if bidi_control(c) {
            Some(0)
        } else {
            Some(font.page_advance(c, size, r.1, r.4).unwrap_or(size / 2))
        }
    })
    .ok()?;
    crate::basic_bidi::reorder_flow(
        &mut lines,
        &refs,
        style.direction,
        &scopes,
        style.white_space_pre,
    );
    let mut widths = vec![0; lines.count as usize];
    for g in &lines.glyphs {
        let w = &mut widths[g.line as usize];
        *w = (*w).max(g.x.saturating_add(g.advance));
    }
    clone_fragments(&mut lines, runs, &mut widths);
    widths.into_iter().max()
}

fn bidi_control(c: char) -> bool {
    matches!(c, '\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
}

pub(crate) fn border_run(node: &crate::box_tree::CssBox, size: u32) -> Run {
    // The object replacement character participates in line breaking
    // and bidi ordering, but never enters shaping.
    (
        "\u{fffc}".into(),
        false,
        node.style.color,
        size,
        false,
        false,
        node.source,
        Vec::new(),
        Some(Decoration::Empty(Box::new(EmptyInline::new(&node.style)))),
        node.style.font_family,
    )
}

pub(crate) fn same_face(a: &Run, b: &Run) -> bool {
    !matches!(a.8, Some(Decoration::Cloned(_)))
        && !matches!(b.8, Some(Decoration::Cloned(_)))
        && empty_inline(a).is_none()
        && empty_inline(b).is_none()
        && a.1 == b.1
        && a.3 == b.3
        && a.4 == b.4
        && a.7 == b.7
        && a.9 == b.9
}

pub(crate) fn empty_inline(run: &Run) -> Option<&EmptyInline> {
    match &run.8 {
        Some(Decoration::Empty(edges)) => Some(edges),
        _ => None,
    }
}

pub(crate) type Run = (
    String,
    bool,
    u32,
    u32,
    bool,
    bool,
    Option<usize>,
    Vec<crate::basic_bidi::Scope>,
    Option<Decoration>,
    Option<crate::computed_style::GenericFamily>,
);

pub(crate) struct Style {
    pub size: u32,
    pub line_height: u32,
    pub explicit_height: bool,
    pub align: TextAlign,
    pub align_last: TextAlign,
    pub tabular_numbers: bool,
    pub direction: Direction,
    pub pre: bool,
    pub background: u32,
    pub indent: i64,
    pub first_line_color: Option<(u32, u32)>,
}

// The bundled face uses proportional digits. Centre single digit clusters
// in the widest digit advance when tabular figures are requested. Both
// intrinsic measurement and painting must use the same advances.
pub(super) fn tabular<F: FontProvider>(
    face: &F,
    text: &str,
    size: u32,
    bold: bool,
    italic: bool,
    clusters: &mut [crate::css_text_page::PageCluster],
) {
    if !text.bytes().any(|c| c.is_ascii_digit()) {
        return;
    }
    let Some(advance) = ('0'..='9')
        .filter_map(|ch| face.page_advance(ch, size, bold, italic))
        .max()
    else {
        return;
    };
    for cluster in clusters {
        if cluster.end == cluster.start.saturating_add(1)
            && text
                .as_bytes()
                .get(cluster.start)
                .is_some_and(u8::is_ascii_digit)
        {
            let gap = advance.saturating_sub(cluster.advance);
            cluster.bitmap.left = cluster
                .bitmap
                .left
                .saturating_add(i32::try_from(gap / 2).unwrap_or(0));
            cluster.advance = cluster.advance.max(advance);
        }
    }
}

/// Darken neutral low-contrast foregrounds against a light e-ink background.
/// Authored chromatic colours must retain their RGB values on colour panels;
/// replacing them with a neutral floor silently discarded their hue.
fn contrast_floor(color: u32, background: u32) -> u32 {
    // Matching colours deliberately suppress the ink while retaining layout.
    if color == background {
        return color;
    }
    let luminance = |c: u32| -> u32 {
        (((c >> 16) & 255) * 299 + ((c >> 8) & 255) * 587 + (c & 255) * 114) / 1000
    };
    let red = (color >> 16) & 255;
    let green = (color >> 8) & 255;
    let blue = color & 255;
    if red == green && green == blue && luminance(background) > 160 && luminance(color) > 128 {
        0x0040_4040
    } else {
        color
    }
}

fn placeholder(size: u32) -> GlyphBitmap {
    let width = (size / 2).max(3);
    let height = size.max(4);
    let mut coverage = vec![0; (width * height) as usize];
    for y in 0..height {
        for x in 0..width {
            if x == 0 || x + 1 == width || y == 0 || y + 1 == height {
                coverage[(y * width + x) as usize] = 255;
            }
        }
    }
    GlyphBitmap {
        left: 0,
        top: -i32::try_from(height).unwrap_or(256),
        width,
        height,
        coverage,
    }
}

/// Byte offset of the next occurrence of `ch` at or after `*offset`,
/// advancing the cursor past it. The placer may re-request a character
/// (e.g. measuring both sides of a line-break decision), so a forward-only
/// scan can miss an occurrence that lies BEHIND the cursor; fall back to
/// scanning the prefix so the cursor always lands on a real occurrence. A
/// byte offset inside a multi-byte character would panic the next slice.
/// The line breaker collapses every ASCII whitespace character (newline, tab,
/// carriage return, form feed) to one `' '` glyph, so a `' '` glyph can come
/// from any of them in the source run.
fn same_char(source: char, glyph: char) -> bool {
    source == glyph || (glyph == ' ' && source.is_ascii_whitespace())
}

fn next_occurrence(text: &str, offset: &mut usize, ch: char) -> usize {
    *offset = (*offset).min(text.len());
    while !text.is_char_boundary(*offset) {
        *offset -= 1;
    }
    let found = text[*offset..]
        .char_indices()
        .find(|(_, c)| same_char(*c, ch))
        .map(|(i, _)| *offset + i)
        .or_else(|| {
            text[..*offset]
                .char_indices()
                .find(|(_, c)| same_char(*c, ch))
                .map(|(i, _)| i)
        });
    let Some(byte) = found else {
        return *offset;
    };
    *offset = byte + ch.len_utf8();
    byte
}

#[allow(clippy::too_many_lines)] // Measurement, baseline and mask placement share the same run data.
#[expect(clippy::type_complexity)]
pub(crate) fn paint<F: FontProvider>(
    runs: &[Run],
    font: &F,
    font_sans: Option<&F>,
    font_mono: Option<&F>,
    style: &Style,
    origin: (i64, i64),
    width: u32,
) -> Result<(Vec<Command>, i64, usize, u32, u32, u32, Option<i64>), &'static str> {
    // Per-leaf family: generic sans/mono map to the supplied faces when the
    // caller provides them; anything else stays on the block face.
    let face_of = |leaf: usize| -> &F {
        match runs[leaf].9 {
            Some(crate::computed_style::GenericFamily::SansSerif) => font_sans.unwrap_or(font),
            Some(crate::computed_style::GenericFamily::Monospace) => font_mono.unwrap_or(font),
            _ => font,
        }
    };
    let refs: Vec<_> = runs.iter().map(|r| (r.0.as_str(), r.1)).collect();
    let size_of = |leaf: usize| runs[leaf].3.clamp(1, 256);
    // Shape compatible font spans across DOM/style boundaries. Colour,
    // decoration and source identity do not break OpenType context.
    let mut shaped: Vec<Option<Vec<crate::css_text_page::PageCluster>>> =
        (0..runs.len()).map(|_| None).collect();
    let mut group_start = 0;
    while group_start < runs.len() {
        if empty_inline(&runs[group_start]).is_some() {
            group_start += 1;
            continue;
        }
        let mut group_end = group_start + 1;
        while group_end < runs.len() && same_face(&runs[group_start], &runs[group_end]) {
            group_end += 1;
        }
        let text: String = runs[group_start..group_end]
            .iter()
            .map(|r| r.0.as_str())
            .collect();
        if let Some(mut clusters) = face_of(group_start).page_shape(
            &text,
            runs[group_start].3.clamp(1, 256),
            runs[group_start].1,
            runs[group_start].4,
        ) {
            if style.tabular_numbers {
                tabular(
                    face_of(group_start),
                    &text,
                    size_of(group_start),
                    runs[group_start].1,
                    runs[group_start].4,
                    &mut clusters,
                );
            }
            let mut base = 0;
            for leaf in group_start..group_end {
                let end = base + runs[leaf].0.len();
                let mut local = Vec::new();
                for c in &clusters {
                    if c.start >= end || c.end <= base {
                        continue;
                    }
                    let origin = c.start >= base;
                    local.push(crate::css_text_page::PageCluster {
                        start: c.start.saturating_sub(base),
                        end: c.end.min(end) - base,
                        advance: if origin { c.advance } else { 0 },
                        missing: origin && c.missing,
                        bitmap: if origin {
                            GlyphBitmap {
                                left: c.bitmap.left,
                                top: c.bitmap.top,
                                width: c.bitmap.width,
                                height: c.bitmap.height,
                                coverage: c.bitmap.coverage.clone(),
                            }
                        } else {
                            GlyphBitmap {
                                left: 0,
                                top: 0,
                                width: 0,
                                height: 0,
                                coverage: Vec::new(),
                            }
                        },
                    });
                }
                shaped[leaf] = Some(local);
                base = end;
            }
        }
        group_start = group_end;
    }
    let mut measure_offsets = vec![0_usize; runs.len()];
    let glyph_width = |ch: char, leaf: usize| {
        if let Some(edges) = empty_inline(&runs[leaf]) {
            return Some(edges.width);
        }
        let size = size_of(leaf);
        let byte = next_occurrence(&runs[leaf].0, &mut measure_offsets[leaf], ch);
        if bidi_control(ch) {
            return Some(0);
        }
        // A space collapsed from a newline or tab is measured and painted as
        // a real space, never as the shaped control-character cluster.
        let collapsed_space = ch == ' '
            && runs[leaf].0[byte..]
                .chars()
                .next()
                .is_some_and(|c| c != ' ');
        if let Some(clusters) = if collapsed_space {
            &None
        } else {
            &shaped[leaf]
        } {
            if let Some(cluster) = clusters
                .get(clusters.partition_point(|c| c.end <= byte))
                .filter(|c| c.start <= byte && c.end > byte)
            {
                return Some(if cluster.start == byte {
                    cluster.advance
                } else {
                    0
                });
            }
        }
        if face_of(leaf).has_glyph(ch, runs[leaf].1) == Some(false) {
            return Some((size / 2).max(3));
        }
        Some(
            face_of(leaf)
                .page_advance(ch, size, runs[leaf].1, runs[leaf].4)
                .unwrap_or((size / 2).max(3)),
        )
    };
    let first_width = u32::try_from((i64::from(width) - style.indent).max(1)).unwrap_or(u32::MAX);
    let mut lines =
        crate::basic_text::place_indented(&refs, width, first_width, style.pre, glyph_width)
            .map_err(|_| "text-layout-bounded")?;
    let scopes: Vec<_> = runs.iter().map(|r| r.7.as_slice()).collect();
    let mirrored =
        crate::basic_bidi::reorder_flow(&mut lines, &refs, style.direction, &scopes, style.pre);
    if lines.glyphs.is_empty() {
        let breaks = runs
            .iter()
            .map(|r| r.0.matches('\u{2028}').count())
            .sum::<usize>();
        return Ok((
            Vec::new(),
            i64::try_from(breaks).unwrap_or(0) * i64::from(style.line_height),
            0,
            0,
            0,
            0,
            None,
        ));
    }
    let mut struts = vec![(0_u32, 0_u32); lines.count as usize];
    for g in &lines.glyphs {
        let size = size_of(g.leaf);
        let (height, baseline) = face_of(g.leaf)
            .page_character_metrics(g.character, size, g.bold, runs[g.leaf].4)
            .map_or((size + 4, i32::try_from(size).unwrap_or(16)), |m| {
                (m.height, m.baseline)
            });
        let baseline = u32::try_from(baseline).unwrap_or(size).min(height);
        let strut = &mut struts[g.line as usize];
        strut.0 = strut.0.max(baseline);
        strut.1 = strut.1.max(height.saturating_sub(baseline));
    }
    let mut line_tops = Vec::with_capacity(struts.len());
    let mut line_heights = Vec::with_capacity(struts.len());
    let mut total_height = 0_i64;
    let honor_height =
        style.explicit_height && style.line_height > 0 && runs.iter().all(|r| r.3 <= style.size);
    for strut in &mut struts {
        let natural = strut.0.saturating_add(strut.1).max(style.size + 4);
        let height = if honor_height {
            style.line_height
        } else {
            style.line_height.max(natural)
        };
        // Author line-height may be smaller than the font's line box.
        let leading = i64::from(height) - i64::from(strut.0) - i64::from(strut.1);
        strut.0 = u32::try_from((i64::from(strut.0) + leading / 2).max(0)).unwrap_or(height);
        line_tops.push(total_height);
        line_heights.push(height);
        total_height += i64::from(height);
    }
    let mut line_widths = vec![0_u32; struts.len()];
    for g in &lines.glyphs {
        line_widths[g.line as usize] =
            line_widths[g.line as usize].max(g.x.saturating_add(g.advance));
    }
    let fragments = clone_fragments(&mut lines, runs, &mut line_widths);
    let line_offset = |line: u32| {
        let measure = if line == 0 { first_width } else { width };
        let available = measure.saturating_sub(line_widths[line as usize]);
        let align =
            if style.align_last != TextAlign::Initial && line as usize + 1 == line_widths.len() {
                style.align_last
            } else {
                style.align
            };
        let offset = match align {
            TextAlign::Center => available / 2,
            TextAlign::Right => available,
            TextAlign::Initial if style.direction == Direction::Rtl => available,
            _ => 0,
        };
        i64::from(offset)
            + if line == 0 && style.direction == Direction::Ltr {
                style.indent
            } else {
                0
            }
    };
    let mut commands = Vec::new();
    for (line, leaf, x, extent) in fragments {
        if let Some(Decoration::Cloned(f)) = &runs[leaf].8 {
            let mut edges = f.edges.clone();
            edges.width = edges.width.saturating_add(extent);
            edges.paint(
                &mut commands,
                runs[leaf].6,
                origin.0
                    + i64::from(x)
                    + line_offset(u32::try_from(line).map_err(|_| "inline-line")?),
                origin.1 + line_tops[line],
                line_heights[line],
            )?;
        }
    }

    let mut missing = 0;
    let mut chips = 0u32;
    let mut chips_padded = 0u32;
    let mut inline_family = 0u32;
    let mut paint_offsets = vec![0_usize; runs.len()];
    let mut from = 0;
    while from < lines.glyphs.len() {
        let first = lines.glyphs[from];
        let mut to = from + 1;
        while to < lines.glyphs.len()
            && lines.glyphs[to].line == first.line
            && lines.glyphs[to].leaf == first.leaf
        {
            to += 1;
        }
        let glyphs = &lines.glyphs[from..to];
        let size = size_of(first.leaf);
        let foreground = style
            .first_line_color
            .filter(|(inherited, _)| first.line == 0 && *inherited == runs[first.leaf].2)
            .map_or(runs[first.leaf].2, |(_, color)| color);
        let offset = line_offset(first.line);
        if let Some(edges) = empty_inline(&runs[first.leaf]) {
            edges.paint(
                &mut commands,
                runs[first.leaf].6,
                origin.0 + i64::from(first.x) + offset,
                origin.1 + line_tops[first.line as usize],
                line_heights[first.line as usize],
            )?;
            from = to;
            continue;
        }
        let mut text_start = usize::MAX;
        let mut text_end = 0;
        let missing_before = missing;
        let mut pens = Vec::new();
        let keep_text =
            face_of(first.leaf).retain_page_text() && !mirrored[from..to].contains(&true);
        let bitmaps: Vec<_> = glyphs
            .iter()
            .enumerate()
            .map(|(local_index, g)| {
                let byte =
                    next_occurrence(&runs[g.leaf].0, &mut paint_offsets[g.leaf], g.character);
                text_start = text_start.min(byte);
                text_end = text_end.max(byte + g.character.len_utf8());
                if keep_text {
                    pens.push((byte, g.x));
                }
                if mirrored[from + local_index] {
                    if let Some(ch) = unicode_bidi_mirroring::get_mirrored(g.character) {
                        if let Some(bitmap) =
                            face_of(g.leaf).page_raster(ch, size, g.bold, runs[g.leaf].4)
                        {
                            return bitmap;
                        }
                    }
                }
                if bidi_control(g.character)
                    || g.character == ' '
                        && runs[g.leaf].0[byte..]
                            .chars()
                            .next()
                            .is_some_and(|c| c != ' ')
                {
                    // Collapsed newline or tab: a space has no ink.
                    return GlyphBitmap {
                        left: 0,
                        top: 0,
                        width: 0,
                        height: 0,
                        coverage: Vec::new(),
                    };
                }
                if let Some(clusters) = &shaped[g.leaf] {
                    if let Some(cluster) = clusters
                        .get(clusters.partition_point(|c| c.end <= byte))
                        .filter(|c| c.start <= byte && c.end > byte)
                    {
                        if cluster.start == byte {
                            missing += usize::from(cluster.missing);
                            return GlyphBitmap {
                                left: cluster.bitmap.left,
                                top: cluster.bitmap.top,
                                width: cluster.bitmap.width,
                                height: cluster.bitmap.height,
                                coverage: cluster.bitmap.coverage.clone(),
                            };
                        }
                        return GlyphBitmap {
                            left: 0,
                            top: 0,
                            width: 0,
                            height: 0,
                            coverage: Vec::new(),
                        };
                    }
                }
                if face_of(g.leaf).has_glyph(g.character, g.bold) != Some(false) {
                    if let Some(bitmap) =
                        face_of(g.leaf).page_raster(g.character, size, g.bold, runs[g.leaf].4)
                    {
                        return bitmap;
                    }
                }
                missing += 1;
                placeholder(size)
            })
            .collect();
        let operator = match &runs[first.leaf].8 {
            Some(Decoration::Cloned(f)) => f.operator,
            _ => None,
        };
        if matches!(operator, Some((_, _, true))) {
            from = to;
            continue;
        }
        let baseline =
            i64::from(struts[first.line as usize].0) + i64::from(operator.map_or(0, |op| op.0));
        let seg_left = glyphs.iter().map(|g| g.x).min().unwrap_or(first.x);
        let seg_extent = glyphs
            .iter()
            .map(|g| g.x.saturating_add(g.advance))
            .max()
            .unwrap_or(seg_left)
            .saturating_sub(seg_left);
        if !std::ptr::eq(face_of(first.leaf), font) {
            // Segment painted in a family other than the block's (e.g.
            // inline code in a prose paragraph): counted, never refused.
            inline_family += 1;
        }
        if let Some(Decoration::Background((chip, pad_left, pad_right))) = runs[first.leaf].8 {
            // Inline-element background (e.g. `code { background: ... }`): one
            // fill per (line, run) segment under the glyphs, covering the
            // glyph-advance extent plus the inline's horizontal padding over
            // the full line height. Vertical padding is not expanded: the
            // chip already spans the line box.
            if seg_extent > 0 && (chip != style.background || pad_left != 0 || pad_right != 0) {
                chips += 1;
                if pad_left != 0 || pad_right != 0 {
                    chips_padded += 1;
                }
                commands.push(Command::Fill {
                    rect: Rect {
                        x: i32::try_from(
                            origin.0 + i64::from(seg_left) - i64::from(pad_left) + offset,
                        )
                        .map_err(|_| "chip-x")?,
                        y: i32::try_from(origin.1 + line_tops[first.line as usize])
                            .map_err(|_| "chip-y")?,
                        width: seg_extent
                            .saturating_add(pad_left)
                            .saturating_add(pad_right),
                        height: line_heights[first.line as usize],
                    },
                    color: Rgb(
                        ((chip >> 16) & 255) as u8,
                        ((chip >> 8) & 255) as u8,
                        (chip & 255) as u8,
                    ),
                    source: Source {
                        node: runs[first.leaf].6,
                        action: None,
                        text_range: None,
                    },
                });
            }
        }
        let left = glyphs
            .iter()
            .zip(&bitmaps)
            .map(|(g, b)| i64::from(g.x) + i64::from(b.left))
            .min()
            .unwrap_or(0);
        let right = glyphs
            .iter()
            .zip(&bitmaps)
            .map(|(g, b)| i64::from(g.x) + i64::from(b.left) + i64::from(b.width))
            .max()
            .unwrap_or(left);
        let ink_top = bitmaps
            .iter()
            .map(|b| baseline + i64::from(b.top))
            .min()
            .unwrap_or(0);
        let ink_bottom = bitmaps
            .iter()
            .map(|b| baseline + i64::from(b.top) + i64::from(b.height))
            .max()
            .unwrap_or(ink_top);
        let w = u32::try_from(right - left).map_err(|_| "glyph-width")?;
        let h = u32::try_from(ink_bottom - ink_top).map_err(|_| "glyph-height")?;
        if w > 0 && h > 0 {
            let count = usize::try_from(w)
                .ok()
                .and_then(|w| w.checked_mul(h as usize))
                .filter(|&n| n <= 4_194_304)
                .ok_or("glyph-mask-budget")?;
            let mut mask = vec![0_u8; count];
            for (g, bitmap) in glyphs.iter().zip(&bitmaps) {
                let dx = i64::from(g.x) + i64::from(bitmap.left) - left;
                let dy = baseline + i64::from(bitmap.top) - ink_top;
                for y in 0..bitmap.height {
                    for x in 0..bitmap.width {
                        let dst =
                            usize::try_from((dy + i64::from(y)) * i64::from(w) + dx + i64::from(x))
                                .map_err(|_| "glyph-index")?;
                        let src = (y * bitmap.width + x) as usize;
                        if dst < mask.len() && src < bitmap.coverage.len() {
                            mask[dst] = mask[dst].max(bitmap.coverage[src]);
                        }
                    }
                }
            }
            let rect = Rect {
                x: i32::try_from(origin.0 + left + offset).map_err(|_| "text-x")?,
                y: i32::try_from(origin.1 + line_tops[first.line as usize] + ink_top)
                    .map_err(|_| "text-y")?,
                width: w,
                height: h,
            };
            if let Some((_, Some(bg), _)) = operator {
                commands.push(Command::Fill {
                    rect,
                    color: crate::basic_page::rgb(bg),
                    source: Source {
                        node: runs[first.leaf].6,
                        action: None,
                        text_range: None,
                    },
                });
            }
            let color = contrast_floor(foreground, style.background);
            let text = if keep_text && missing == missing_before {
                runs[first.leaf]
                    .0
                    .get(text_start..text_end)
                    .and_then(|text| {
                        let mut positions = pens
                            .into_iter()
                            .map(|(byte, x)| {
                                Some((
                                    byte.checked_sub(text_start)?,
                                    i32::try_from(i64::from(x) - left).ok()?,
                                ))
                            })
                            .collect::<Option<Vec<_>>>()?;
                        positions.sort_unstable_by_key(|pen| pen.0);
                        Some(Box::new(crate::display_list::TextRun {
                            text: text.to_owned(),
                            pens: positions,
                            baseline: i32::try_from(baseline - ink_top).ok()?,
                            size,
                            bold: first.bold,
                            italic: runs[first.leaf].4,
                            monospace: font_mono
                                .is_some_and(|mono| std::ptr::eq(face_of(first.leaf), mono)),
                        }))
                    })
            } else {
                None
            };
            commands.push(Command::GlyphRun {
                text,
                bounds: rect,
                layout: rect,
                coverage: mask,
                color: Rgb(
                    ((color >> 16) & 255) as u8,
                    ((color >> 8) & 255) as u8,
                    (color & 255) as u8,
                ),
                source: Source {
                    node: runs[first.leaf].6,
                    action: None,
                    text_range: Some((text_start, text_end)),
                },
            });
        }
        if runs[first.leaf].5 {
            let color = contrast_floor(foreground, style.background);
            commands.push(Command::Fill {
                rect: Rect {
                    x: i32::try_from(origin.0 + i64::from(seg_left) + offset)
                        .map_err(|_| "underline-x")?,
                    y: i32::try_from(origin.1 + line_tops[first.line as usize] + baseline + 1)
                        .map_err(|_| "underline-y")?,
                    width: seg_extent,
                    height: (size / 16).max(1),
                },
                color: Rgb(
                    ((color >> 16) & 255) as u8,
                    ((color >> 8) & 255) as u8,
                    (color & 255) as u8,
                ),
                source: Source {
                    node: runs[first.leaf].6,
                    action: None,
                    text_range: None,
                },
            });
        }
        from = to;
    }
    Ok((
        commands,
        total_height,
        missing,
        chips,
        chips_padded,
        inline_family,
        struts.first().map(|s| i64::from(s.0)),
    ))
}

#[cfg(test)]
mod tests {
    use super::contrast_floor;
    #[test]
    fn cursor_remeasurement_and_absent_collapsed_space_stay_on_boundaries() {
        let text = "a’ब";
        let mut cursor = 0;
        assert_eq!(super::next_occurrence(text, &mut cursor, 'a'), 0);
        assert_eq!(super::next_occurrence(text, &mut cursor, '’'), 1);
        assert_eq!(super::next_occurrence(text, &mut cursor, 'a'), 0);
        assert!(text.is_char_boundary(cursor));
        // A collapsed space can have originated from a tab or newline.
        assert_eq!(super::next_occurrence(text, &mut cursor, ' '), 1);
        assert_eq!(cursor, 1);
        assert_eq!(super::next_occurrence(text, &mut cursor, 'ब'), 4);
        assert_eq!(cursor, text.len());
    }

    #[test]
    fn collapsed_space_maps_back_to_the_source_whitespace_character() {
        for (text, at) in [("x;\ny", 2), ("x;\ty", 2), ("x; y", 2), ("x;\r\ny", 2)] {
            let mut cursor = 0;
            assert_eq!(super::next_occurrence(text, &mut cursor, 'x'), 0);
            assert_eq!(super::next_occurrence(text, &mut cursor, ';'), 1);
            assert_eq!(super::next_occurrence(text, &mut cursor, ' '), at);
        }
        assert!(super::same_char('\n', ' ') && super::same_char('\u{c}', ' '));
        // NBSP is not collapsed whitespace and a letter never matches a space.
        assert!(!super::same_char('\u{a0}', ' ') && !super::same_char('a', ' '));
        assert!(!super::same_char('\n', 'a'));
    }

    #[test]
    fn chromatic_text_keeps_authored_rgb_even_above_neutral_floor() {
        for colour in [
            0x00d0_7010,
            0x00ff_ff00,
            0x0000_ffff,
            0x00ff_aabb,
            0x00ff_00ff,
        ] {
            assert_eq!(contrast_floor(colour, 0x00ff_ffff), colour);
        }
    }

    #[test]
    fn light_text_on_light_paper_is_darkened() {
        assert_eq!(contrast_floor(0x00ff_ffff, 0x00ff_ffff), 0x00ff_ffff);
        assert!(contrast_floor(0x00aa_aaaa, 0x00ff_ffff) <= 0x007f_7f7f);
        assert_eq!(contrast_floor(0x0011_2233, 0x00ff_ffff), 0x0011_2233);
        assert_eq!(contrast_floor(0x00ff_ffff, 0x0011_1111), 0x00ff_ffff);
    }
}
