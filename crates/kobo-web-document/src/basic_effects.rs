//! Hard shadows, background clipping and fragmentation of a painted column.
use super::{rgb, table, Command, Rect, Source};
use crate::computed_style::{Clip, Computed, PageShadow};

#[derive(Clone, Copy)]
pub(super) struct Edges(pub i64, pub i64, pub i64, pub i64);
impl Edges {
    fn inset(self, [t, r, b, l]: [u32; 4]) -> Self {
        Self(
            self.0 + i64::from(l),
            self.1 + i64::from(t),
            self.2 - i64::from(r),
            self.3 - i64::from(b),
        )
    }
    pub fn padding(self, s: &Computed) -> Self {
        self.inset(s.decor.used_border())
    }
    pub fn background(self, s: &Computed) -> Self {
        match s.decor.colour_clip() {
            Clip::Border => self,
            Clip::Padding => self.padding(s),
            Clip::Content => self.inset([
                s.padding_top,
                s.padding_right,
                s.padding_bottom,
                s.padding_left,
            ]),
        }
    }
    pub fn rect(self) -> Option<Rect> {
        let Self(x, y, r, b) = self;
        (r > x && b > y).then_some(())?;
        Some(Rect {
            x: x.try_into().ok()?,
            y: y.try_into().ok()?,
            width: (r - x).try_into().ok()?,
            height: (b - y).try_into().ok()?,
        })
    }
    #[allow(
        clippy::many_single_char_names,
        reason = "Box coordinates and the four edges of the cutout"
    )]
    pub fn shadow(self, s: PageShadow, node: Option<usize>) -> Vec<Command> {
        let Self(x, y, r, b) = self;
        let spread = if s.inset {
            -i64::from(s.spread)
        } else {
            i64::from(s.spread)
        };
        let dx = i64::from(s.dx);
        let dy = i64::from(s.dy);
        let displaced = Self(
            x + dx - spread,
            y + dy - spread,
            r + dx + spread,
            b + dy + spread,
        );
        let (outer, hole) = if s.inset {
            (self, displaced)
        } else {
            (displaced, self)
        };
        let Self(x, y, r, b) = outer;
        let (l, t, u, v) = (hole.0.max(x), hole.1.max(y), hole.2.min(r), hole.3.min(b));
        let pieces = if l >= u || t >= v {
            [outer, Self(0, 0, 0, 0), Self(0, 0, 0, 0), Self(0, 0, 0, 0)]
        } else {
            [
                Self(x, y, r, t),
                Self(x, v, r, b),
                Self(x, t, l, v),
                Self(u, t, r, v),
            ]
        };
        pieces
            .into_iter()
            .filter_map(Self::rect)
            .map(|rect| Command::Fill {
                rect,
                color: rgb(s.rgb),
                source: Source {
                    node,
                    action: None,
                    text_range: None,
                },
            })
            .collect()
    }
}

/// Each column maps to a horizontal track and a row offset. A row
/// taller than an outer fragment resumes in the next outer column.
#[derive(Clone, Copy)]
pub(super) struct ColumnRows {
    pub columns: i64,
    pub height: i64,
    pub gap: i64,
    pub outer: Option<(i64, i64)>,
}

impl ColumnRows {
    /// Return the horizontal index, paint offset and next source boundary.
    pub fn slot(self, offset: i64) -> (i64, i64, i64) {
        let row_size = self.columns * self.height;
        let row = offset.max(0) / row_size;
        let local = offset - row * row_size;
        let (top, height) = if let Some((outer, capacity)) = self.outer {
            let top = row * ((self.height + outer - 1) / outer) * outer;
            let remaining = capacity - top;
            (
                top,
                if remaining > 0 {
                    self.height.min(remaining)
                } else {
                    self.height
                },
            )
        } else {
            (row * (self.height + self.gap), self.height)
        };
        let col = (local / height).max(0);
        (
            col,
            top + local - col * height,
            row * row_size + ((col + 1) * height).min(row_size),
        )
    }
}

/// Round a column start once, after accumulating the fractional part of
/// every preceding column. Overflow columns continue at the same pitch.
#[derive(Clone, Copy)]
pub(super) struct ColumnPitch {
    pub span: i64,
    pub count: i64,
}

impl ColumnPitch {
    pub fn offset(self, column: i64) -> i64 {
        (column
            .saturating_mul(self.span)
            .saturating_add(self.count / 2))
            / self.count
    }
}

/// Split solid areas at fragmentainer edges. Keep a glyph's mask and its
/// hit-test bounds together, and never replicate a page full of glyphs.
pub(super) fn fragment(
    list: &mut Vec<Command>,
    start: usize,
    top: i64,
    step: ColumnPitch,
    height: i64,
    rows: Option<ColumnRows>,
) -> bool {
    if height <= 0 || step.span < step.count {
        return false;
    }
    let slot = |offset: i64| {
        rows.map_or_else(
            || {
                let col = (offset / height).max(0);
                (col, offset - col * height, (col + 1) * height)
            },
            |r| r.slot(offset),
        )
    };
    let mut extra = 0usize;
    for cmd in &list[start..] {
        match cmd {
            Command::PushClip(_) | Command::PopClip | Command::BgImage { .. } => return false,
            Command::Fill { rect, .. } => {
                extra = extra.saturating_add(
                    usize::try_from(
                        i64::from(rect.height)
                            / rows
                                .and_then(|r| r.outer)
                                .map_or(height, |(h, _)| height.min(h))
                            + if rows.is_some() { 2 } else { 1 },
                    )
                    .unwrap_or(usize::MAX),
                );
                if extra > 4096 {
                    return false;
                }
            }
            Command::GlyphRun { .. } => {}
        }
    }
    for mut cmd in list.split_off(start) {
        match &mut cmd {
            Command::Fill {
                rect,
                color,
                source,
            } => {
                let mut y = i64::from(rect.y) - top;
                let end = y + i64::from(rect.height);
                while y < end {
                    let (column, offset, next) = slot(y);
                    let bottom = end.min(next);
                    if let (Ok(x), Ok(dy)) = (
                        (i64::from(rect.x) + step.offset(column)).try_into(),
                        (top + offset).try_into(),
                    ) {
                        list.push(Command::Fill {
                            rect: Rect {
                                x,
                                y: dy,
                                width: rect.width,
                                height: u32::try_from(bottom - y).unwrap_or(rect.height),
                            },
                            color: *color,
                            source: *source,
                        });
                    }
                    y = bottom;
                }
            }
            Command::GlyphRun { layout, .. } => {
                let y = i64::from(layout.y) - top;
                let (column, offset, _) = slot(y);
                if table::move_commands(
                    std::slice::from_mut(&mut cmd),
                    step.offset(column),
                    offset - y,
                )
                .is_ok()
                {
                    list.push(cmd);
                }
            }
            _ => list.push(cmd),
        }
    }
    true
}

/// The Page display list carries opaque ink. Approximate group opacity
/// over white paper without allocating another full-page surface.
pub(super) fn fade(commands: &mut [Command], alpha: u8) {
    let mix = |channel: u8| {
        u8::try_from(255 - ((255 - u16::from(channel)) * u16::from(alpha) + 127) / 255)
            .unwrap_or(255)
    };
    for command in commands {
        if let Command::GlyphRun { color, .. } | Command::Fill { color, .. } = command {
            color.0 = mix(color.0);
            color.1 = mix(color.1);
            color.2 = mix(color.2);
        }
    }
}

// Merge overlapping item intervals so a spanning item is never crossed by
// a separator. Bound both the inferred gaps and the intersection count.
fn occupied(mut intervals: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    intervals.sort_unstable();
    let mut merged: Vec<(i64, i64)> = Vec::new();
    for (start, end) in intervals {
        if let Some(last) = merged.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        merged.push((start, end));
    }
    merged
}
pub(super) fn grid_rules(
    plan: &super::tracks::Plan,
    style: &Computed,
    origin: (i64, i64),
    node: Option<usize>,
) -> Vec<Command> {
    let mut out = Vec::new();
    let page = style.page;
    if page.column_rule.is_none() && page.row_rule.is_none() {
        return out;
    }
    let xs = occupied(
        plan.items
            .iter()
            .map(|&(_, x, _, w, _)| (x, x + i64::from(w)))
            .collect(),
    );
    let ys = occupied(
        plan.items
            .iter()
            .map(|&(_, _, y, _, h)| (y, y + h))
            .collect(),
    );
    if xs.is_empty() || ys.is_empty() || xs.len().saturating_mul(ys.len()) > 256 {
        return out;
    }
    let (left, top) = origin;
    for vertical in [!page.rule_overlap, page.rule_overlap] {
        let (axis, spans, rule) = if vertical {
            (&xs, &ys, page.column_rule)
        } else {
            (&ys, &xs, page.row_rule)
        };
        let Some(rule) = rule else {
            continue;
        };
        let (width, color) = rule.resolve(style.color);
        let size = i64::from(width);
        let full = [(spans[0].0, spans[spans.len() - 1].1)];
        let sections = if page.rule_break {
            spans.as_slice()
        } else {
            &full
        };
        for pair in axis.windows(2) {
            let start = (pair[0].1 + pair[1].0 - size) / 2;
            for &(lo, hi) in sections {
                let edges = if vertical {
                    Edges(left + start, top + lo, left + start + size, top + hi)
                } else {
                    Edges(left + lo, top + start, left + hi, top + start + size)
                };
                if let Some(rect) = edges.rect() {
                    out.push(Command::Fill {
                        rect,
                        color: rgb(color),
                        source: Source {
                            node,
                            action: None,
                            text_range: None,
                        },
                    });
                }
            }
        }
    }
    out
}
