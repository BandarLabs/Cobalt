//! The same line breaker serves pagination, hit testing and painting. Text
//! stays in source order even when the first column is on the right.
use super::{
    draw_rich_text, fill_clipped, fit_within, measure_run_in, rich_run_at, tone, Face, FontSize,
    Layout, LayoutKind, LayoutNode, Node, ParagraphAlignment, Rect, RichTextSpan, Screen, Surface,
    TextHit, TextPresentation, UnicodeSegmentation, UnicodeWidthChar, MAX_LAYOUT_NODES,
};

/// Each leaf can open with its own chapter title, in either reading order.
pub(super) fn openings(screen: &Screen) -> [Option<super::NodeId>; 2] {
    let mut ids = [None; 2];
    if screen.book_margins {
        for node in &screen.nodes {
            if matches!(node, Node::Flex { .. } | Node::Spacer { .. }) {
                continue;
            }
            let id = node.id();
            let side = screen.book.get(&id).map(|f| f.axis);
            ids[usize::from(side == Some(Axis::Right))].get_or_insert(id);
            if !side.is_some_and(Axis::plate) || ids.iter().all(Option::is_some) {
                break;
            }
        }
    }
    ids
}

/// A gutter of four tight spaces, shared with pagination.
#[must_use]
pub fn column_width(width: i32, gap: i32) -> i32 {
    ((width - gap * 4) / 2).max(1)
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Axis {
    #[default]
    Horizontal,
    Rl,
    Lr,
    Left,
    Right,
}
impl Axis {
    #[must_use]
    pub const fn plate(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
    #[must_use]
    pub const fn vertical(self) -> bool {
        matches!(self, Self::Rl | Self::Lr)
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Ruby {
    pub start: usize,
    pub end: usize,
    pub reading: String,
    pub under: bool,
}
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Format {
    pub axis: Axis,
    pub upright: bool,
    pub under: bool,
    pub lane: bool,
    pub duplex: bool,
    pub heading: bool,
    pub leading: u16,
    pub ruby: Vec<Ruby>,
}

#[derive(Clone, Copy)]
struct Unit<'a> {
    start: usize,
    end: usize,
    advance: i32,
    base: i32,
    notes: &'a [Ruby],
}
struct Line<'a> {
    cells: Vec<Unit<'a>>,
    length: i32,
}

impl Format {
    const fn size(&self) -> FontSize {
        if self.heading {
            FontSize::Title
        } else {
            FontSize::Body
        }
    }
    /// Reserve an annotation lane on all fragments of the same paragraph.
    #[must_use]
    pub fn pitch(&self, face: Face) -> i32 {
        let size = self.size();
        let em = size.em_in(face).clamp(1, 512);
        let minimum = if self.lane {
            em + (1 + i32::from(self.duplex)) * FontSize::Caption.em_in(face).clamp(1, 512)
        } else {
            em
        };
        let leading = i32::from(self.leading).clamp(145, 300);
        (minimum + self.gutter(face)).max(em * leading / 100)
    }

    fn gutter(&self, face: Face) -> i32 {
        if self.duplex {
            self.size().em_in(face).clamp(1, 512) / 4
        } else {
            0
        }
    }

    fn sideways(&self, s: &str) -> bool {
        self.axis.vertical()
            && !self.upright
            && s.chars()
                .next()
                .is_some_and(|ch| ch.width() == Some(1) || "「」『』（）【】ー…".contains(ch))
    }

    fn advance(&self, s: &str, face: Face, style: TextPresentation, size: FontSize) -> i32 {
        if self.axis.vertical() && !self.sideways(s) {
            size.em_in(face).max(1)
        } else {
            measure_run_in(s, size, face, style).max(1)
        }
    }

    fn lines<'a>(
        &'a self,
        text: &str,
        spans: &[RichTextSpan],
        extent: i32,
        face: Face,
    ) -> Vec<Line<'a>> {
        let mut out = Vec::new();
        let mut cells: Vec<Unit<'_>> = Vec::new();
        let mut length = 0i32;
        let mut skip = 0;
        let mut notes = self.ruby.as_slice();
        for (at, g) in text.grapheme_indices(true) {
            if at < skip {
                continue;
            }
            while notes.first().is_some_and(|r| r.start < at) {
                notes = &notes[1..];
            }
            let style = rich_run_at(at, text.len(), spans).1;
            let mut unit = Unit {
                start: at,
                end: at + g.len(),
                advance: 0,
                base: self.advance(g, face, style, self.size()),
                notes: &[],
            };
            if let Some(r) = notes.first().filter(|r| r.start == at) {
                let mut end = r.end;
                let mut count = 1;
                while let Some(other) = notes.get(count).filter(|n| n.start < end) {
                    end = end.max(other.end);
                    count += 1;
                }
                let (group_notes, rest) = notes.split_at(count);
                notes = rest;
                if let Some(group) = text.get(at..end) {
                    let base = group.graphemes(true).fold(0i32, |n, c| {
                        n.saturating_add(self.advance(c, face, style, self.size()))
                    });
                    let mut widths = [0i32; 2];
                    for note in group_notes {
                        let width = &mut widths[usize::from(note.under)];
                        *width = note.reading.graphemes(true).fold(*width, |n, c| {
                            n.saturating_add(self.advance(c, face, style, FontSize::Caption))
                        });
                    }
                    if base <= extent {
                        unit.end = end;
                        unit.base = base;
                        unit.advance = widths[0].max(widths[1]).min(extent);
                        unit.notes = group_notes;
                    }
                }
            }
            skip = unit.end;
            unit.advance = unit.advance.max(unit.base);
            if !cells.is_empty() && (length.saturating_add(unit.advance) > extent || g == "\n") {
                // Keep paired punctuation on the inside of a line and
                // carry a complete Latin word where there is room.
                let mut split = cells.len();
                let last = &text[cells[split - 1].start..cells[split - 1].end];
                if split > 1
                    && ("、。，．）〕］｝〉》」』】！？".contains(g)
                        || "（〔［｛〈《「『【".contains(last))
                {
                    split -= 1;
                } else if g.starts_with(|c: char| c.is_ascii_alphanumeric()) {
                    let mut word = split;
                    while word > 0
                        && text[cells[word - 1].start..cells[word - 1].end]
                            .starts_with(|c: char| c.is_ascii_alphanumeric())
                    {
                        word -= 1;
                    }
                    if word > 0 {
                        split = word;
                    }
                }
                let mut carry = cells.split_off(split);
                let mut space = carry.iter().fold(0i32, |n, u| n.saturating_add(u.advance));
                if space.saturating_add(unit.advance) > extent {
                    cells.append(&mut carry);
                    space = 0;
                }
                out.push(Line {
                    cells,
                    length: length - space,
                });
                length = space;
                cells = carry;
            }
            if g != "\n" {
                length = length.saturating_add(unit.advance);
                cells.push(unit);
            }
        }
        if !cells.is_empty() {
            out.push(Line { cells, length });
        }
        out
    }

    #[must_use]
    pub fn ranges(
        &self,
        text: &str,
        spans: &[RichTextSpan],
        extent: i32,
        face: Face,
    ) -> Vec<(usize, usize)> {
        self.lines(text, spans, extent, face)
            .iter()
            .filter_map(|line| Some((line.cells.first()?.start, line.cells.last()?.end)))
            .collect()
    }
}

fn slot(vertical: bool, along: i32, across: i32, length: i32, breadth: i32) -> Rect {
    if vertical {
        Rect {
            x: across,
            y: along,
            width: breadth,
            height: length,
        }
    } else {
        Rect {
            x: along,
            y: across,
            width: length,
            height: breadth,
        }
    }
}

impl Format {
    fn place(
        &self,
        node: &Node,
        rect: Rect,
        face: Face,
        mut emit: impl FnMut(&str, Rect, TextPresentation, FontSize, Option<(usize, usize)>),
    ) {
        let Node::RichText {
            text,
            spans,
            presentation,
            ..
        } = node
        else {
            return;
        };
        let vertical = self.axis.vertical();
        let extent = if vertical { rect.height } else { rect.width };
        let pitch = self.pitch(face);
        let lane = if self.lane {
            FontSize::Caption.em_in(face).clamp(1, 512)
        } else {
            0
        };
        let first = if vertical { rect.y } else { rect.x };
        for (i, line) in self
            .lines(text, spans, extent, face)
            .into_iter()
            .enumerate()
        {
            let step = i32::try_from(i).unwrap_or(i32::MAX).saturating_mul(pitch);
            if step >= if vertical { rect.width } else { rect.height } {
                break;
            }
            let cross = match self.axis {
                Axis::Rl => rect.x + rect.width - step - pitch,
                Axis::Lr => rect.x + step,
                _ => rect.y + step,
            };
            let before = self.duplex || vertical == self.under;
            let gap = self.gutter(face);
            let cross = cross + gap / 2;
            let body = pitch - lane * (1 + i32::from(self.duplex)) - gap;
            let across = cross + if before { lane } else { 0 };
            let mut along = first
                + match presentation.alignment {
                    ParagraphAlignment::Center => (extent - line.length) / 2,
                    ParagraphAlignment::End => extent - line.length,
                    _ => 0,
                }
                .max(0);
            for u in line.cells {
                let style = rich_run_at(u.start, text.len(), spans).1;
                let base = &text[u.start..u.end];
                // A single reading can span several base characters. Share
                // its extra width once across the group, never once per cell.
                let count = if u.advance > u.base {
                    i32::try_from(base.graphemes(true).count())
                        .unwrap_or(1)
                        .max(1)
                } else {
                    1
                };
                let gap = (u.advance - u.base) / count;
                let mut pos = along + gap / 2;
                for (rel, c) in base.grapheme_indices(true) {
                    let n = self.advance(c, face, style, self.size());
                    let start = u.start + rel;
                    emit(
                        c,
                        slot(vertical, pos, across, n, body),
                        style,
                        self.size(),
                        Some((start, start + c.len())),
                    );
                    pos += n + gap;
                }
                for reading in u.notes {
                    let annotation = &reading.reading;
                    let cells = i32::try_from(base.chars().count()).unwrap_or(1).max(1);
                    let boundary = |at| {
                        let n = i32::try_from(text[u.start..at].chars().count()).unwrap_or(0);
                        along + u.advance.saturating_mul(n) / cells
                    };
                    let start = boundary(reading.start);
                    let room = boundary(reading.end) - start;
                    let size = FontSize::Caption;
                    let natural = annotation
                        .graphemes(true)
                        .fold(0i32, |total, c| {
                            total.saturating_add(self.advance(c, face, style, size))
                        })
                        .max(1);
                    let mut pos = start + (room - natural).max(0) / 2;
                    let cross = if vertical == reading.under {
                        cross
                    } else {
                        across + body
                    };
                    for c in annotation.graphemes(true) {
                        let advance = self
                            .advance(c, face, style, size)
                            .saturating_mul(room.min(natural))
                            .div_euclid(natural)
                            .max(1);
                        emit(
                            c,
                            slot(vertical, pos, cross, advance, lane),
                            style,
                            size,
                            None,
                        );
                        pos += advance;
                    }
                }
                along += u.advance;
            }
        }
    }
}

pub(super) fn layout(
    node: &Node,
    format: &Format,
    area: Rect,
    offset: &mut i32,
    layout: &mut Layout,
) -> i32 {
    let id = node.id();
    if let Node::Picture { handle, source, .. } = node {
        let half = area.width / 2;
        let (width, height) = fit_within(*source, half, area.height);
        let x = area.x + half - if format.axis == Axis::Left { width } else { 0 };
        let rect = Rect {
            x,
            y: area.y + (area.height - height) / 2,
            width,
            height,
        };
        layout.nodes.push(LayoutNode {
            id,
            rect,
            kind: LayoutKind::Picture(*handle),
            text_lines: Vec::new(),
        });
        return area.height;
    }
    let Node::RichText {
        text,
        spans,
        selection,
        links,
        ..
    } = node
    else {
        return 0;
    };
    let face = layout.prose_face;
    let vertical = format.axis.vertical();
    let extent = if vertical { area.height } else { area.width };
    let lines = format.lines(text, spans, extent, face).len();
    let breadth = format
        .pitch(face)
        .saturating_mul(i32::try_from(lines).unwrap_or(1));
    let rect = if vertical {
        let width = breadth.min((area.width - *offset).max(0));
        let x = area.x
            + if format.axis == Axis::Rl {
                area.width - *offset - width
            } else {
                *offset
            };
        *offset += width;
        Rect { x, width, ..area }
    } else {
        Rect {
            height: breadth.min(area.height),
            ..area
        }
    };
    layout.nodes.push(LayoutNode {
        id,
        rect,
        kind: LayoutKind::BookText,
        text_lines: vec![text.clone()],
    });
    let mut words = text.unicode_word_indices().peekable();
    format.place(node, rect, face, |_, cell, _, _, source| {
        let Some((start, end)) = source else { return };
        let Some(cell) = cell.intersection(rect) else {
            return;
        };
        if let Some(selection) = selection {
            while words
                .peek()
                .is_some_and(|(at, word)| *at + word.len() <= start)
            {
                words.next();
            }
            if let Some(&(at, word)) = words.peek().filter(|(at, _)| *at < end) {
                let offset = |i| {
                    selection
                        .offset
                        .saturating_add(u32::try_from(i).unwrap_or(0))
                };
                layout.text_hits.push((
                    cell,
                    TextHit {
                        context: selection.context,
                        start: offset(at),
                        end: offset(at + word.len()),
                    },
                ));
            }
        }
        if let Some(link) = links
            .iter()
            .find(|link| link.start < end && link.end > start)
        {
            if layout.nodes.len() < MAX_LAYOUT_NODES {
                layout.nodes.push(LayoutNode {
                    id,
                    rect: cell,
                    kind: LayoutKind::QuietLink(link.action),
                    text_lines: Vec::new(),
                });
            }
        }
    });
    rect.height
}

/// Keep the underlying character in the book and in copied text. Only the
/// raster sees a vertical presentation form when a publisher has no alternate.
fn vertical_form(c: &str) -> Option<char> {
    let ch = c.chars().next()?;
    if c.len() != ch.len_utf8() {
        return None;
    }
    let i = "，、。．：；！？…—（）｛｝〔〕【】《》〈〉「」『』［］"
        .chars()
        .position(|x| x == ch)?;
    "︐︑︒︒︓︔︕︖︙︱︵︶︷︸︹︺︻︼︽︾︿﹀﹁﹂﹃﹄﹇﹈"
        .chars()
        .nth(i)
}

fn alternate(
    surface: &mut Surface,
    cell: Rect,
    clip: Rect,
    c: &str,
    size: FontSize,
    face: Face,
    style: TextPresentation,
) -> bool {
    let Some(ch) = c.chars().next().filter(|ch| ch.len_utf8() == c.len()) else {
        return false;
    };
    let em = size.em_in(face);
    let x = cell.x + (cell.width - em) / 2;
    let y = cell.y + (cell.height - em) / 2;
    let mut draw = || {
        super::with_typesetter(face, |t| {
            t.draw_vertical(ch, size, &mut |dx, dy, a| {
                if clip.contains(x + dx, y + dy) {
                    surface.blend(x + dx, y + dy, tone::INK, a);
                }
            })
        })
        .unwrap_or(false)
    };

    if match style.book_font {
        Some(font) => super::with_reading_font(Some(font), &mut draw),
        None => draw(),
    } {
        return true;
    }
    let Some(form) = vertical_form(c) else {
        return false;
    };
    super::with_reading_font(None, || {
        if !super::with_typesetter(face, |t| t.has_glyph(form, face)).unwrap_or(false) {
            return false;
        }
        let height = size.line_height_in(face);
        let rect = Rect {
            x,
            y: cell.y + (cell.height - height) / 2,
            width: em,
            height,
        };
        draw_rich_text(
            surface,
            form.encode_utf8(&mut [0; 4]),
            rect,
            size,
            face,
            TextPresentation {
                book_font: None,
                ..style
            },
            tone::INK,
            clip,
        );
        true
    })
}

pub(super) fn paint(
    screen: &Screen,
    node: &LayoutNode,
    surface: &mut Surface,
    face: Face,
    clip: Rect,
) {
    let Some(format) = screen.book.get(&node.id) else {
        return;
    };
    let Some(source) = screen.nodes.iter().find(|n| n.id() == node.id) else {
        return;
    };
    let Some(clip) = clip.intersection(node.rect) else {
        return;
    };
    format.place(source, node.rect, face, |c, cell, style, size, _| {
        let Some(clip) = clip.intersection(cell) else {
            return;
        };
        if style.highlighted {
            fill_clipped(surface, cell, 200, clip);
        }
        if format.axis.vertical() && alternate(surface, cell, clip, c, size, face, style) {
            return;
        }
        let width = measure_run_in(c, size, face, style).clamp(1, 512);
        // Align the raster with the metrics of the face that will draw
        // this run. A punctuation subset may have a very short ascent.
        let height = style
            .book_font
            .map_or_else(
                || size.line_height_in(face),
                |font| super::with_reading_font(Some(font), || size.line_height_in(face)),
            )
            .clamp(1, 512);
        let turn = format.sideways(c);
        if !turn && width <= cell.width && size.em_in(face) <= cell.height + 1 {
            let punctuation = format.axis.vertical() && matches!(c, "。" | "、" | "，" | "．");
            let shift = if punctuation { width / 2 } else { 0 };
            let rect = Rect {
                x: cell.x + (cell.width - width) / 2 + shift,
                y: cell.y + (cell.height - height) / 2 - shift,
                width,
                height,
            };
            draw_rich_text(surface, c, rect, size, face, style, tone::INK, clip);
            return;
        }
        // Rasterize sideways text at the selected size and rotate the ink,
        // leaving the logical hit rectangle in page coordinates.
        let mut scratch = Surface::new(
            usize::try_from(width).unwrap_or(1),
            usize::try_from(height).unwrap_or(1),
        );
        let bounds = Rect {
            x: 0,
            y: 0,
            width,
            height,
        };
        draw_rich_text(
            &mut scratch,
            c,
            bounds,
            size,
            face,
            style,
            tone::INK,
            bounds,
        );
        let crop = (height - size.em_in(face)).max(0) / 2;
        let ink_height = height - 2 * crop;
        let (w, h) = if turn {
            (ink_height, width)
        } else {
            (width, ink_height)
        };
        let dw = w.min(cell.width).max(1);
        let dh = h.min(cell.height).max(1);
        for y in 0..dh {
            for x in 0..dw {
                let a = x * w / dw;
                let b = y * h / dh;
                let (sx, sy) = if turn {
                    (b, ink_height - 1 - a)
                } else {
                    (a, b)
                };
                let ink = scratch.pixels[usize::try_from((sy + crop) * width + sx).unwrap_or(0)];
                let px = cell.x + (cell.width - dw) / 2 + x;
                let py = cell.y + (cell.height - dh) / 2 + y;
                if ink < tone::PAPER && clip.contains(px, py) {
                    surface.blend(px, py, tone::INK, 255 - ink);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NodeId, ParagraphPresentation};

    #[test]
    fn only_the_first_heading_on_each_leaf_can_open_it() {
        let heading = |id| Node::Heading {
            id: NodeId(id),
            level: 2,
            text: "Chapter".into(),
        };
        let mut screen = Screen::new(1, vec![heading(1), heading(2), heading(3)]);
        screen.book_margins = true;
        assert_eq!(openings(&screen), [Some(NodeId(1)), None]);
        for (id, axis) in [(1, Axis::Right), (2, Axis::Right), (3, Axis::Left)] {
            screen.book.insert(
                NodeId(id),
                Format {
                    axis,
                    ..Format::default()
                },
            );
        }
        assert_eq!(openings(&screen), [Some(NodeId(3)), Some(NodeId(1))]);
    }

    #[test]
    fn a_long_reading_cannot_push_its_last_kanji_into_the_next_word() {
        let node = Node::RichText {
            id: NodeId(1),
            text: "清浄な".into(),
            spans: Vec::new(),
            links: Vec::new(),
            presentation: ParagraphPresentation::default(),
            selection: None,
            formulae: Vec::new(),
        };
        let rect = Rect {
            x: 0,
            y: 0,
            width: 1000,
            height: 1000,
        };
        for axis in [Axis::Horizontal, Axis::Rl, Axis::Lr] {
            let fmt = Format {
                axis,
                lane: true,
                ruby: vec![Ruby {
                    start: 0,
                    end: "清浄".len(),
                    reading: "しょうじょう".into(),
                    under: false,
                }],
                ..Format::default()
            };
            let mut intervals = Vec::new();
            fmt.place(&node, rect, Face::Reading, |_, cell, _, _, range| {
                if range.is_some() {
                    intervals.push(if axis.vertical() {
                        (cell.y, cell.y + cell.height)
                    } else {
                        (cell.x, cell.x + cell.width)
                    });
                }
            });
            assert_eq!(intervals.len(), 3);
            assert!(
                intervals.windows(2).all(|pair| pair[0].1 <= pair[1].0),
                "{intervals:?}"
            );
        }
    }
}
