//! Bounded item geometry for flex and grid formatting contexts. Each solve
//! covers one level. Descendant text, images and links use the Page painter.
// Taffy computes in CSS pixels using f32. Its layout() returns pixel-rounded
// coordinates. Only signed origins and nonnegative dimensions cross back.
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
use super::{pad_or_zero, BoxKind, FontProvider, Length, Margin, Painter};
use crate::computed_style as css;
use taffy::prelude::*;

pub(super) struct Plan {
    pub width: u32,
    pub height: i64,
    pub items: Vec<(usize, i64, i64, u32, i64)>,
}

fn dimension(n: Length) -> Dimension {
    match n {
        Length::Px(x) => length(x as f32),
        Length::Percent(p) if p <= 1_000_000 => percent(p as f32 / 10000.),
        _ => auto(),
    }
}
fn margin(m: Margin, size: u32) -> LengthPercentageAuto {
    match m {
        Margin::Px(n) => length(n as f32),
        Margin::Percent(n) => percent(n as f32 / 10000.),
        Margin::Auto => auto(),
        Margin::Subpixel(n) => length(n as f32 / 64.),
        Margin::Em(n) => length(n as f32 * size as f32 / 10000.),
    }
}
fn gap(n: Length, em: u32) -> LengthPercentage {
    match n {
        Length::Px(x) => length(x as f32),
        Length::Percent(p) if p & css::LENGTH_EM_FLAG != 0 => {
            length((p & !css::LENGTH_EM_FLAG) as f32 * em as f32 / 10000.)
        }
        Length::Percent(p) => percent(p as f32 / 10000.),
        Length::Auto => zero(),
    }
}
fn distribution(a: css::JustifyContent) -> AlignContent {
    use css::JustifyContent as J;
    match a {
        J::Center => AlignContent::Center,
        J::FlexStart => AlignContent::FlexStart,
        J::FlexEnd => AlignContent::FlexEnd,
        J::SpaceBetween => AlignContent::SpaceBetween,
        J::SpaceAround => AlignContent::SpaceAround,
        J::SpaceEvenly => AlignContent::SpaceEvenly,
    }
}
fn alignment(a: css::AlignItems) -> AlignItems {
    use css::AlignItems as A;
    match a {
        A::Center => AlignItems::Center,
        A::FlexStart => AlignItems::FlexStart,
        A::FlexEnd => AlignItems::FlexEnd,
        A::Stretch => AlignItems::Stretch,
    }
}
fn tracks(t: css::Tracks, available: u32) -> Vec<GridTemplateComponent<String>> {
    use css::Track;
    let count = if t.repeat == 0 {
        match t.items[0] {
            Track::Px(n) => (available / u32::from(n.max(1))).clamp(1, 128),
            _ => 1,
        }
    } else {
        u32::from(t.repeat)
    };
    t.items[..usize::from(t.len).min(t.items.len())]
        .iter()
        .cycle()
        .take(usize::from(t.len) * count as usize)
        .map(|item| match *item {
            Track::Auto => auto(),
            Track::Px(n) => length(f32::from(n)),
            Track::Fraction(n) => fr(f32::from(n) / 1000.),
            Track::Percent(n) => percent(f32::from(n) / 10000.),
            Track::Fit(n) => fit_content(length(f32::from(n))),
        })
        .collect()
}
fn placement(a: i16, b: i16) -> Line<GridPlacement<String>> {
    let at = |n| if n == 0 { auto() } else { line(n) };
    Line {
        start: at(a),
        end: at(b),
    }
}
fn item_style(s: &css::Computed) -> Style {
    let p = s.page;
    let padding = |x| length(pad_or_zero(x) as f32);
    Style {
        box_sizing: if s.box_sizing == css::BoxSizing::BorderBox {
            BoxSizing::BorderBox
        } else {
            BoxSizing::ContentBox
        },
        size: Size {
            width: dimension(s.width),
            height: dimension(s.height),
        },
        aspect_ratio: match s.page.aspect_ratio {
            (0, _) | (_, 0) => None,
            (x, y) => Some(f32::from(x) / f32::from(y)),
        },
        min_size: Size {
            width: dimension(s.min_width),
            height: dimension(s.min_height),
        },
        max_size: Size {
            width: dimension(s.max_width),
            height: dimension(s.positioned.max_height),
        },
        padding: Rect {
            top: padding(s.padding_top),
            right: padding(s.padding_right),
            bottom: if p.padding_bottom_percent > 0 {
                percent(f32::from(p.padding_bottom_percent) / 10000.)
            } else {
                padding(s.padding_bottom)
            },
            left: padding(s.padding_left),
        },
        margin: Rect {
            top: margin(s.margin_top, s.font_size),
            right: margin(s.margin_right, s.font_size),
            bottom: margin(s.margin_bottom, s.font_size),
            left: margin(s.margin_left, s.font_size),
        },
        grid_row: placement(p.grid_row_start, p.grid_row_end),
        grid_column: placement(p.grid_column_start, p.grid_column_end),
        flex_grow: s.flex_grow as f32,
        flex_shrink: s.flex_shrink as f32,
        flex_basis: dimension(s.flex_basis),
        align_self: p.align_self.map(alignment),
        ..Style::default()
    }
}

impl<F: FontProvider> Painter<'_, F> {
    // Place fixed-size float runs from either edge. A clearance or a full
    // row advances to the bottom of the existing exclusion rectangles.
    fn float_rows(&mut self, index: usize, width: u32) -> Option<Plan> {
        use css::{Clear, Float, Position};
        let node = &self.tree.boxes[index];
        let mut left = 0;
        let mut right = i64::from(width);
        let mut top = 0;
        let mut bottom = 0;
        let mut items = Vec::new();
        let mut floats = 0;
        for &child in &node.children {
            let b = &self.tree.boxes[child];
            if b.kind == BoxKind::Text && b.text.as_deref().is_some_and(|t| t.trim().is_empty()) {
                continue;
            }
            let style = b.style;
            let pos = style.positioned;
            if pos.position == Position::Absolute
                && matches!(style.width, Length::Px(_))
                && matches!(style.height, Length::Px(_))
            {
                let (_, w, _) = self.block_child_hgeom(child, width);
                if let Length::Px(h) = style.height {
                    items.push((child, 0, top, w, i64::from(h)));
                }
                continue;
            }
            if pos.position != Position::Static || matches!(b.kind, BoxKind::Image | BoxKind::Table)
            {
                return None;
            }
            if pos.clear == Clear::Both {
                left = 0;
                right = i64::from(width);
                top = bottom;
                if pos.float == Float::None && b.children.is_empty() && style.height == Length::Auto
                {
                    continue;
                }
            }
            let Length::Px(height) = style.height else {
                return None;
            };
            if pos.float == Float::None && !(style.width == Length::Px(0) && b.children.is_empty())
            {
                return None;
            }
            if style.width == Length::Auto {
                return None;
            }
            let (_, w, _) = self.block_child_hgeom(child, width);
            let h = i64::from(height)
                + if style.box_sizing == css::BoxSizing::ContentBox {
                    i64::from(pad_or_zero(style.padding_top))
                        + i64::from(pad_or_zero(style.padding_bottom))
                } else {
                    0
                };
            let ml = self.margin_px_el(child, style.margin_left, width);
            let mr = self.margin_px_el(child, style.margin_right, width);
            let mt = self.margin_px_el(child, style.margin_top, width);
            let mb = self.margin_px_el(child, style.margin_bottom, width);
            let outer = ml + i64::from(w) + mr;
            if right - left < outer {
                left = 0;
                right = i64::from(width);
                top = bottom;
            }
            let x = match pos.float {
                Float::Right => {
                    right -= outer;
                    right + ml
                }
                Float::Left => {
                    left += outer;
                    left - outer + ml
                }
                Float::None => left,
            };
            floats += usize::from(pos.float != Float::None);
            items.push((child, x, top + mt, w, h));
            bottom = bottom.max(top + mt + h + mb);
        }
        (floats >= 2).then_some(Plan {
            width,
            height: bottom,
            items,
        })
    }

    #[allow(
        clippy::too_many_lines,
        clippy::many_single_char_names,
        reason = "Admit and solve one container with a single bounded layout tree"
    )]
    pub(super) fn track_plan(
        &mut self,
        index: usize,
        width: u32,
        style: &css::Computed,
    ) -> Option<Plan> {
        use css::{Display as D, Flow, Wrap};
        let node = &self.tree.boxes[index];
        let p = style.page;
        let grid = matches!(style.display, D::Grid | D::InlineGrid);
        let kids = &node.children;
        if kids.is_empty()
            || kids.len() > 512
            || matches!(style.positioned.position, css::Position::Fixed) && node.parent.is_none()
        {
            return None;
        }
        if node.kind != BoxKind::Flex
            && kids.iter().any(|&id| {
                let pos = self.tree.boxes[id].style.positioned;
                pos.float == css::Float::Right || pos.clear != css::Clear::None
            })
        {
            if let Some(plan) = self.float_rows(index, width) {
                return Some(plan);
            }
        }
        let floats = kids
            .iter()
            .filter(|&&c| self.tree.boxes[c].kind != BoxKind::Text)
            .count()
            > 1
            && kids
                .iter()
                .filter(|&&c| self.tree.boxes[c].kind != BoxKind::Text)
                .all(|&c| self.tree.boxes[c].style.positioned.float == css::Float::Left);
        let inline = kids
            .iter()
            .filter(|&&c| self.tree.boxes[c].kind == BoxKind::InlineBlock)
            .count()
            > 1
            && kids.iter().all(|&c| {
                let b = &self.tree.boxes[c];
                (b.kind == BoxKind::InlineBlock && matches!(b.style.width, Length::Px(_)))
                    || (b.kind == BoxKind::Text
                        && b.text.as_deref().is_some_and(|t| t.trim().is_empty()))
            });
        if node.kind != BoxKind::Flex && !((inline || floats) && kids.len() > 1) {
            return None;
        }
        if !grid
            && !floats
            && !inline
            && p.flex_direction == Flow::Row
            && p.flex_wrap == Wrap::NoWrap
            && style.justify_content == css::JustifyContent::FlexStart
            && !matches!(style.display, D::InlineFlex)
            && !p.vertical_flow
            && p.align_content.is_none()
            && !matches!(style.height, Length::Px(_))
            // Multi-word labels need shaped intrinsic widths to avoid
            // wrapping their final word. Preserve the bounded overflow
            // fallback for rows containing unbreakable tokens.
            && !kids.iter().all(|&c| {
                let item = &self.tree.boxes[c];
                item.kind == BoxKind::Block
                    && item.style.width == Length::Auto
                    && item.children.len() == 1
                    && self.tree.boxes[item.children[0]].text.as_deref().is_some_and(|s|s.split_whitespace().nth(1).is_some())
            })
            && !kids
                .iter()
                .any(|&id| matches!(self.tree.boxes[id].style.margin_left,Margin::Px(n) if n!=0))
            && !kids
                .iter()
                .any(|&c| self.tree.boxes[c].style.flex_basis != Length::Auto)
        {
            return None;
        }
        let mut tree: TaffyTree<Size<f32>> = TaffyTree::new();
        let mut children = Vec::new();
        let mut indices = Vec::new();
        for &child in kids {
            let b = &self.tree.boxes[child];
            let text = b.kind == BoxKind::Text;
            if inline && node.kind != BoxKind::Flex && b.text.as_deref() == Some("\u{2028}") {
                // A forced line break separates two rows of atomic inline
                // boxes. It consumes no height or paint of its own.
                let split = Style {
                    size: Size {
                        width: length(width as f32),
                        height: length(0.),
                    },
                    flex_shrink: 0.,
                    ..Style::default()
                };
                children.push(tree.new_leaf(split).ok()?);
                indices.push(child);
                continue;
            }
            if text && b.text.as_deref().is_none_or(|x| x.trim().is_empty()) {
                continue;
            }
            if matches!(b.kind, BoxKind::Table | BoxKind::Image)
                || matches!(
                    b.style.positioned.position,
                    css::Position::Absolute | css::Position::Fixed
                )
            {
                return None;
            }
            let s = if text {
                css::Computed::INITIAL
            } else {
                b.style
            };
            let mut item = item_style(&s);
            if let (Some(ratio), Length::Px(height)) = (item.aspect_ratio, style.height) {
                if !grid
                    && p.flex_direction == Flow::Row
                    && s.width == Length::Auto
                    && s.height == Length::Auto
                    && style.align_items == css::AlignItems::Stretch
                    && s.page.align_self.is_none()
                {
                    item.size.width = length(height as f32 * ratio);
                }
            }
            if p.flex_wrap != Wrap::NoWrap
                && s.page.self_baseline == Some(false)
                && matches!(s.width,Length::Px(n) if n>=width)
            {
                // A full-width row has no siblings to share its baseline.
                item.align_self = None;
            }
            if (floats || inline) && node.kind != BoxKind::Flex {
                item.flex_shrink = 0.;
            }
            let mut w = 0.;
            let mut h = 0.;
            if text || self.deep_pure_inline(&b.children) {
                w = if s.width == Length::Auto && !grid {
                    self.intrinsic_text_width(child, style.font_size)
                } else {
                    self.estimate_text_width(child, style.font_size)
                } as f32;
                if w > 0. {
                    let size = self.font_size(child);
                    let hard_breaks = b
                        .children
                        .iter()
                        .filter(|&&id| self.tree.boxes[id].text.as_deref() == Some("\u{2028}"))
                        .count();
                    h = b.style.used_line_height(size + 4).unwrap_or(size + 4) as f32
                        * (hard_breaks + 1) as f32;
                }
            } else {
                for &id in &b.children {
                    let k = &self.tree.boxes[id];
                    if k.kind == BoxKind::Text {
                        continue;
                    }
                    if let Length::Px(n) = k.style.width {
                        w = f32::max(w, n as f32);
                    } else if floats
                        && k.style.page.intrinsic_width
                        && self.deep_pure_inline(&k.children)
                    {
                        let mut advance = 0_i64;
                        let mut pending = false;
                        let (runs, _) = self.collect_runs_of(&k.children, k.style.color).ok()?;
                        let face = self.face_for(id);
                        if let Some(decorated) =
                            crate::basic_text_paint::decorated_width(&runs, face, &k.style)
                        {
                            advance = i64::from(decorated);
                        } else {
                            for (text, bold, _, size, italic, ..) in runs {
                                let size = if size == 0 { k.style.font_size } else { size };
                                for ch in text.chars() {
                                    if ch.is_ascii_whitespace() {
                                        pending = advance > 0;
                                        continue;
                                    }
                                    if pending {
                                        advance += i64::from(
                                            face.page_advance(' ', size, bold, italic)
                                                .unwrap_or(size / 4),
                                        );
                                        pending = false;
                                    }
                                    advance += i64::from(
                                        face.page_advance(ch, size, bold, italic)
                                            .unwrap_or(size / 2),
                                    );
                                }
                            }
                        }
                        let edges = pad_or_zero(k.style.padding_left)
                            .saturating_add(pad_or_zero(k.style.padding_right));
                        w = f32::max(w, (advance as f32 + edges as f32).min(width as f32));
                    }
                    if let Length::Px(n) = k.style.height {
                        h += n as f32;
                    }
                }
            }
            children.push(
                tree.new_leaf_with_context(
                    item,
                    Size {
                        width: w,
                        height: h,
                    },
                )
                .ok()?,
            );
            indices.push(child);
        }
        if indices.is_empty() {
            return None;
        }
        let mut direction = match p.flex_direction {
            Flow::Row => FlexDirection::Row,
            Flow::RowReverse => FlexDirection::RowReverse,
            Flow::Column => FlexDirection::Column,
            Flow::ColumnReverse => FlexDirection::ColumnReverse,
        };
        let mut wrap = match p.flex_wrap {
            Wrap::NoWrap => FlexWrap::NoWrap,
            Wrap::Wrap => FlexWrap::Wrap,
            Wrap::Reverse => FlexWrap::WrapReverse,
        };
        if (floats || inline) && node.kind != BoxKind::Flex {
            wrap = FlexWrap::Wrap;
        }
        if p.vertical_flow {
            direction = match direction {
                FlexDirection::Row => FlexDirection::Column,
                FlexDirection::RowReverse => FlexDirection::ColumnReverse,
                FlexDirection::Column => FlexDirection::RowReverse,
                FlexDirection::ColumnReverse => FlexDirection::Row,
            };
            if matches!(
                direction,
                FlexDirection::Column | FlexDirection::ColumnReverse
            ) {
                wrap = match wrap {
                    FlexWrap::Wrap => FlexWrap::WrapReverse,
                    FlexWrap::WrapReverse => FlexWrap::Wrap,
                    FlexWrap::NoWrap => wrap,
                };
            }
        } else if style.direction == css::Direction::Rtl
            && matches!(direction, FlexDirection::Row | FlexDirection::RowReverse)
        {
            direction = if direction == FlexDirection::Row {
                FlexDirection::RowReverse
            } else {
                FlexDirection::Row
            };
        }
        let intrinsic = p.intrinsic_width
            || (style.width == Length::Auto
                && (p.vertical_flow || matches!(style.display, D::InlineGrid | D::InlineFlex)));
        let mut root_style = item_style(style);
        root_style.margin = zero();
        root_style.size.width = if intrinsic {
            auto()
        } else {
            length(width as f32)
        };
        // The caller passes the outer width, including borders and padding.
        if root_style.box_sizing == BoxSizing::ContentBox {
            if let Length::Px(h) = style.height {
                root_style.size.height = length(
                    h.saturating_add(pad_or_zero(style.padding_top))
                        .saturating_add(pad_or_zero(style.padding_bottom))
                        as f32,
                );
            }
        }
        root_style.box_sizing = BoxSizing::BorderBox;
        root_style.display = if grid { Display::Grid } else { Display::Flex };
        let track_width = match style.max_width {
            Length::Px(px) => width.min(px),
            Length::Percent(p) => {
                width.min(u32::try_from(u64::from(width) * u64::from(p) / 10000).unwrap_or(width))
            }
            Length::Auto => width,
        };
        root_style.grid_template_columns = tracks(p.grid_columns, track_width);
        root_style.grid_template_rows = tracks(p.grid_rows, width);
        root_style.flex_direction = direction;
        root_style.flex_wrap = wrap;
        root_style.gap = Size {
            width: gap(style.column_gap, style.font_size),
            height: gap(p.row_gap, style.font_size),
        };
        root_style.align_items = Some(alignment(style.align_items));
        root_style.justify_content = Some(if p.justify_left {
            AlignContent::Start
        } else if grid && style.justify_content == css::JustifyContent::FlexStart {
            AlignContent::Stretch
        } else {
            distribution(style.justify_content)
        });
        root_style.align_content = p
            .align_content
            .map(distribution)
            .or_else(|| grid.then_some(AlignContent::Stretch));
        if node.kind != BoxKind::Flex {
            let empty_baselines = inline
                && kids.iter().all(|&id| {
                    let item = &self.tree.boxes[id];
                    item.children.is_empty()
                        && item.style.vertical_align == css::VerticalAlign::Baseline
                });
            let bottom = empty_baselines
                || inline
                    && kids.iter().any(|&id| {
                        self.tree.boxes[id].style.vertical_align == css::VerticalAlign::Bottom
                    });
            root_style.align_items = Some(if bottom {
                AlignItems::End
            } else {
                AlignItems::Start
            });
            root_style.align_content = Some(AlignContent::Start);
        }
        if grid && p.grid_columns.repeat == 0 && p.grid_columns.len == 0 {
            root_style.grid_auto_flow = GridAutoFlow::Column;
        }
        let root = tree.new_with_children(root_style, &children).ok()?;
        tree.compute_layout_with_measure(
            root,
            Size {
                width: if intrinsic {
                    AvailableSpace::MaxContent
                } else {
                    AvailableSpace::Definite(width as f32)
                },
                height: AvailableSpace::MaxContent,
            },
            |known, _, _, context, _| {
                let base = context.copied().unwrap_or(Size::ZERO);
                Size {
                    width: known.width.unwrap_or(base.width),
                    height: known.height.unwrap_or(base.height),
                }
            },
        )
        .ok()?;
        let root_layout = tree.layout(root).ok()?;
        let mut plan = Plan {
            width: root_layout.size.width as u32,
            height: root_layout.size.height as i64,
            items: Vec::new(),
        };
        for (id, i) in children.into_iter().zip(indices) {
            if inline && self.tree.boxes[i].text.as_deref() == Some("\u{2028}") {
                continue;
            }
            let rect = tree.layout(id).ok()?;
            plan.items.push((
                i,
                rect.location.x as i64,
                rect.location.y as i64,
                rect.size.width as u32,
                rect.size.height as i64,
            ));
        }
        if node.kind == BoxKind::Flex
            && !grid
            && direction == FlexDirection::Row
            && wrap == FlexWrap::NoWrap
        {
            // Equal-font items can share first or last baselines by
            // aligning the corresponding outer line edges after margins.
            for last in [false, true] {
                let mut line = None;
                for &(i, _, y, _, h) in &plan.items {
                    if self.tree.boxes[i].style.page.self_baseline == Some(last) {
                        line = Some(line.map_or(if last { y + h } else { y }, |old: i64| {
                            if last {
                                old.min(y + h)
                            } else {
                                old.max(y)
                            }
                        }));
                    }
                }
                if let Some(value) = line {
                    for (i, _, y, _, h) in &mut plan.items {
                        if self.tree.boxes[*i].style.page.self_baseline == Some(last) {
                            *y = if last { value - *h } else { value };
                        }
                    }
                }
            }
            self.stats.approx("flex-row-basic");
        }
        Some(plan)
    }
}
