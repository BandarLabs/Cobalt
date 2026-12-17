//! Shared-column rectangular table paint for the basic engine.
//! Unsupported structures are counted, never painted as independent flex rows.
use super::{rgb, Painter};
use crate::box_tree::BoxKind;
use crate::computed_style::{BorderColor, BorderStyle, Direction, Length, Position};
use crate::css_text_page::FontProvider;
use crate::display_list::{Command, Rect, Source};
use crate::table_layout::{size_columns, CellIntrinsic};

type TableRow = (Option<usize>, Vec<usize>);

impl<F: FontProvider> Painter<'_, F> {
    /// Formatting whitespace beside a block is not another content block.
    /// Box generation may wrap that whitespace in an anonymous block.
    fn table_formatting_space(&self, index: usize) -> bool {
        let mut stack = vec![index];
        let mut visits = 0;
        while let Some(index) = stack.pop() {
            visits += 1;
            if visits > 4096 {
                return false;
            }
            let node = &self.tree.boxes[index];
            match node.kind {
                BoxKind::Text
                    if node.text.as_deref().is_some_and(|text| {
                        text.chars()
                            .all(|ch| matches!(ch, ' ' | '\t' | '\n' | '\r' | '\x0c'))
                    }) => {}
                BoxKind::AnonymousBlock => stack.extend(node.children.iter().copied()),
                _ => return false,
            }
        }
        true
    }

    /// Capture a first line through ordinary static flow and nested tables.
    /// Flex/replaced/positioned subtrees still need their own baseline rules.
    fn cell_baseline_stack_admitted(&self, cell: usize) -> bool {
        let mut stack = self.tree.boxes[cell].children.clone();
        let mut visits = 0;
        while let Some(index) = stack.pop() {
            visits += 1;
            if visits > 4096 {
                return false;
            }
            let node = &self.tree.boxes[index];
            if node.kind == BoxKind::Table {
                continue;
            }
            if !matches!(
                node.kind,
                BoxKind::Block | BoxKind::AnonymousBlock | BoxKind::Inline | BoxKind::Text
            ) || node.style.positioned.position != crate::computed_style::Position::Static
                || node.style.positioned.float != crate::computed_style::Float::None
                || node.style.positioned.hidden
            {
                return false;
            }
            stack.extend_from_slice(&node.children);
        }
        true
    }

    /// Remove only single-child, layout-neutral block wrapper chains. Never
    /// merge sibling blocks or discard their margins, edges or alignment.
    fn table_inline_children(&self, cell: usize) -> Result<Vec<usize>, &'static str> {
        use crate::computed_style::{Float, Margin};
        let base = self.tree.boxes[cell].style;
        let mut children = self.tree.boxes[cell].children.clone();
        for _ in 0..64 {
            if children.is_empty() || self.deep_pure_inline(&children) {
                return Ok(children);
            }
            children.retain(|index| !self.table_formatting_space(*index));
            if children.is_empty() {
                return Ok(children);
            }
            if children.len() != 1 {
                return Err("table-cell-content");
            }
            let node = &self.tree.boxes[children[0]];
            let cs = node.style;
            if !matches!(node.kind, BoxKind::Block | BoxKind::AnonymousBlock)
                || cs.width != Length::Auto
                || cs.height != Length::Auto
                || cs.min_width != Length::Auto
                || cs.max_width != Length::Auto
                || cs.min_height != Length::Auto
                || cs.margin_top != Margin::Px(0)
                || cs.margin_bottom != Margin::Px(0)
                || cs.margin_left != Margin::Px(0)
                || cs.margin_right != Margin::Px(0)
                || [
                    cs.padding_top,
                    cs.padding_right,
                    cs.padding_bottom,
                    cs.padding_left,
                ] != [0; 4]
                || cs.decor.has_painted_border()
                || cs.used_background_color().is_some()
                || cs.positioned.position != Position::Static
                || cs.positioned.hidden
                || cs.positioned.float != Float::None
                || cs.overflow_hidden
                || cs.box_shadow.is_some()
                || cs.paints_outline()
                || cs.direction != base.direction
                || cs.unicode_bidi != base.unicode_bidi
                || cs.font_family != base.font_family
                || cs.font_family_list != base.font_family_list
                || cs.font_size != base.font_size
                || cs.line_height_number != base.line_height_number
                || cs.line_height_precise != base.line_height_precise
                || cs.line_height != base.line_height
                || cs.text_align != base.text_align
                || cs.white_space_pre
                || cs.white_space_nowrap
            {
                return Err("table-cell-content");
            }
            children.clone_from(&node.children);
        }
        Err("table-cell-wrapper-bound")
    }

    /// Min/max-content measurement with the Page view font hooks. Adjacent
    /// compatible style runs are shaped together, preserving word context.
    fn table_intrinsic(&mut self, cell: usize) -> Result<(u32, u32), &'static str> {
        let node = &self.tree.boxes[cell];
        if node.children.is_empty() {
            return Ok((0, 0));
        }
        let children = match self.table_inline_children(cell) {
            Ok(children) => children,
            Err("table-cell-content") => return self.block_intrinsic(cell, 0),
            Err(reason) => return Err(reason),
        };
        self.inline_intrinsic(cell, &children)
    }

    /// Min/max-content widths of cell content that holds blocks or nested tables. Every piece
    /// must be measurable; anything else refuses, so the table keeps its stacked fallback.
    fn block_intrinsic(&mut self, owner: usize, depth: usize) -> Result<(u32, u32), &'static str> {
        use crate::computed_style::Margin;
        if depth > 8 {
            return Err("table-cell-wrapper-bound");
        }
        let kids: Vec<usize> = self.tree.boxes[owner].children.clone();
        let (mut min, mut max) = (0_u32, 0_u32);
        let mut group: Vec<usize> = Vec::new();
        let mut parts: Vec<(u32, u32)> = Vec::new();
        for child in kids.iter().copied().chain(std::iter::once(usize::MAX)) {
            let inline = child != usize::MAX
                && !self.table_formatting_space(child)
                && self.deep_pure_inline(&[child]);
            if inline {
                group.push(child);
                continue;
            }
            if !group.is_empty() {
                let taken = std::mem::take(&mut group);
                parts.push(self.inline_intrinsic(owner, &taken)?);
            }
            if child == usize::MAX || self.table_formatting_space(child) {
                continue;
            }
            let node = &self.tree.boxes[child];
            let cs = node.style;
            match node.kind {
                BoxKind::Inline if node.children.is_empty() => {
                    // A replaced image the painter does not draw still reserves its authored width.
                    let width = if let Length::Px(width) = cs.width {
                        width
                    } else {
                        0
                    };
                    parts.push((width, width));
                }
                BoxKind::Inline => parts.push(self.block_intrinsic(child, depth + 1)?),
                // Reserved images carry their measured width on the box. A linked
                // logo can occupy its own column even before its bytes arrive.
                BoxKind::Image if node.children.is_empty() => {
                    let Length::Px(width @ 1..) = cs.width else {
                        return Err("table-cell-content");
                    };
                    parts.push((width, width));
                }
                BoxKind::Block | BoxKind::AnonymousBlock | BoxKind::InlineBlock => {
                    let edges = [cs.padding_left, cs.padding_right];
                    if edges.contains(&crate::computed_style::PADDING_UNREPRESENTABLE) {
                        return Err("table-cell-content");
                    }
                    let (Margin::Px(ml), Margin::Px(mr)) = (cs.margin_left, cs.margin_right) else {
                        return Err("table-cell-content");
                    };
                    if ml < 0 || mr < 0 {
                        return Err("table-cell-content");
                    }
                    let border = cs.decor.used_border();
                    let extra = cs
                        .padding_left
                        .checked_add(cs.padding_right)
                        .and_then(|v| v.checked_add(border[1]))
                        .and_then(|v| v.checked_add(border[3]))
                        .and_then(|v| v.checked_add(u32::try_from(ml).ok()?))
                        .and_then(|v| v.checked_add(u32::try_from(mr).ok()?))
                        .ok_or("table-cell-edges")?;
                    let (mut lo, mut hi) = self.block_intrinsic(child, depth + 1)?;
                    if let Length::Px(width) = cs.width {
                        lo = width;
                        hi = width;
                    }
                    parts.push((
                        lo.checked_add(extra).ok_or("table-cell-edges")?,
                        hi.checked_add(extra).ok_or("table-cell-edges")?,
                    ));
                }
                BoxKind::Table => parts.push(self.nested_table_widths(child)?),
                _ => return Err("table-cell-content"),
            }
        }
        for (lo, hi) in parts {
            min = min.max(lo);
            max = max.max(hi);
        }
        Ok((min, max))
    }

    /// Dry-runs a nested table twice, at no room and at unbounded room, to read its minimum and
    /// maximum outer widths. Percent widths count as auto, and nothing painted survives.
    fn nested_table_widths(&mut self, table: usize) -> Result<(u32, u32), &'static str> {
        if self.table_measure_depth >= 3 {
            return Err("table-measure-nesting");
        }
        let before = self.stats.clone();
        let baseline_capture = self.cell_baseline_capture.take();
        let visits = self.visits;
        self.table_measure_depth += 1;
        let mut widths = [0_u32; 2];
        let mut outcome = Ok(());
        for (slot, available) in widths.iter_mut().zip([0_u32, 100_000]) {
            let mut scratch = Vec::new();
            match self.layout_table(table, 0, 0, available, &mut scratch, (0, 0)) {
                Ok(_) => *slot = self.table_outer_width,
                Err(reason) => {
                    outcome = Err(reason);
                    break;
                }
            }
        }
        self.table_measure_depth -= 1;
        self.stats = before;
        self.cell_baseline_capture = baseline_capture;
        self.visits = visits;
        outcome?;
        Ok((widths[0], widths[1].max(widths[0])))
    }

    fn inline_intrinsic(
        &mut self,
        cell: usize,
        children: &[usize],
    ) -> Result<(u32, u32), &'static str> {
        let node = &self.tree.boxes[cell];
        if children.is_empty() {
            return Ok((0, 0));
        }
        let (runs, _) = self.collect_runs_of(children, node.style.color)?;
        let face = self.face_for(cell);
        let mut min = 0_u32;
        let mut max = 0_u32;
        let mut word = 0_u32;
        let mut pending_space = false;
        let mut longest = 0;
        let mut start = 0;
        let mut bytes = 0_usize;
        while start < runs.len() {
            let mut end = start + 1;
            while end < runs.len() && crate::basic_text_paint::same_face(&runs[start], &runs[end]) {
                end += 1;
            }
            let text: String = runs[start..end].iter().map(|run| run.0.as_str()).collect();
            bytes = bytes.checked_add(text.len()).ok_or("table-measure-bound")?;
            if bytes > 65_536 {
                return Err("table-measure-bound");
            }
            let size = runs[start].3.clamp(1, 256);
            let bold = runs[start].1;
            let italic = runs[start].4;
            let mut measured = Vec::new();
            if let Some(edges) = crate::basic_text_paint::empty_inline(&runs[start]) {
                measured.push((text.clone(), edges.width));
            } else if let Some(mut clusters) = face.page_shape(&text, size, bold, italic) {
                if self.tabular_numbers(cell) {
                    crate::basic_text_paint::tabular(
                        face,
                        &text,
                        size,
                        bold,
                        italic,
                        &mut clusters,
                    );
                }
                for cluster in clusters {
                    let piece = text
                        .get(cluster.start..cluster.end)
                        .ok_or("table-shape-range")?;
                    measured.push((piece.to_owned(), cluster.advance));
                }
            } else {
                for ch in text.chars() {
                    measured.push((
                        ch.to_string(),
                        face.page_advance(ch, size, bold, italic)
                            .ok_or("table-font-metrics")?,
                    ));
                }
            }
            for (piece, advance) in measured {
                if piece == "\u{2028}" || (node.style.white_space_pre && piece.contains('\n')) {
                    longest = longest.max(max);
                    min = min.max(word);
                    word = 0;
                    max = 0;
                    pending_space = false;
                    continue;
                }
                if piece.chars().all(|c| c.is_ascii_whitespace()) {
                    min = min.max(word);
                    word = 0;
                    pending_space = max > 0;
                    continue;
                }
                if pending_space {
                    let space = face
                        .page_advance(' ', size, bold, italic)
                        .ok_or("table-font-metrics")?;
                    max = max.checked_add(space).ok_or("table-measure-overflow")?;
                    pending_space = false;
                }
                max = max.checked_add(advance).ok_or("table-measure-overflow")?;
                word = word.checked_add(advance).ok_or("table-measure-overflow")?;
                if piece.ends_with(['-', '/', '\u{2010}', '\u{2013}']) {
                    min = min.max(word);
                    word = 0;
                }
            }
            start = end;
        }
        let maximum = max.max(longest);
        Ok((
            if node.style.white_space_nowrap {
                maximum
            } else {
                min.max(word)
            },
            maximum,
        ))
    }

    // Column boxes participate in sizing and backgrounds, never in row flow.
    // Flatten a group to its covered half-open column range, keeping the group
    // first so the more specific column backgrounds paint above it.
    fn column_boxes(
        &self,
        table: usize,
        count: usize,
    ) -> Result<Vec<(usize, usize, usize)>, &'static str> {
        let mut result = Vec::new();
        let mut start = 0;
        for &id in &self.tree.boxes[table].children {
            let node = &self.tree.boxes[id];
            if node.kind != BoxKind::TableColumn {
                continue;
            }
            if start >= count {
                return Err("table-column-count");
            }
            let mark = result.len();
            result.push((id, start, start + 1));
            let mut end = start;
            for &c in &node.children {
                if self.table_formatting_space(c) {
                    continue;
                }
                if self.tree.boxes[c].kind != BoxKind::TableColumn || end >= count {
                    return Err("table-column-child");
                }
                result.push((c, end, end + 1));
                end += 1;
            }
            start = end.max(start + 1);
            result[mark].2 = start;
        }
        Ok(result)
    }

    /// CSS 2.2 section 17.2.1: consecutive cells lacking a row parent
    /// receive an anonymous row. Whitespace-only inter-cell text is ignored.
    fn table_rows(&self, table: usize) -> Result<Vec<TableRow>, &'static str> {
        let mut rows = Vec::new();
        let mut anonymous = Vec::new();
        let mut stack: Vec<_> = self.tree.boxes[table]
            .children
            .iter()
            .rev()
            .copied()
            .collect();
        let mut visits = 0;
        while let Some(index) = stack.pop() {
            visits += 1;
            if visits > 4096 {
                return Err("table-structure-bound");
            }
            let node = &self.tree.boxes[index];
            match node.kind {
                BoxKind::TableCaption | BoxKind::TableColumn if node.parent == Some(table) => {}
                BoxKind::TableCell => anonymous.push(index),
                BoxKind::TableRow => {
                    if !anonymous.is_empty() {
                        rows.push((None, std::mem::take(&mut anonymous)));
                    }
                    rows.push((Some(index), node.children.clone()));
                }
                BoxKind::TableRowGroup => {
                    if !anonymous.is_empty() {
                        rows.push((None, std::mem::take(&mut anonymous)));
                    }
                    let d = node.style.decor;
                    let horizontal = d.used_border()[1] == 0
                        && d.used_border()[3] == 0
                        && d.border_style
                            .iter()
                            .all(|v| matches!(v, BorderStyle::Solid | BorderStyle::None));
                    if (d.has_painted_border()
                        && !(self.tree.boxes[table].style.border_collapse && horizontal))
                        || (node.style.used_background_color().is_some()
                            && node.parent != Some(table))
                    {
                        return Err("table-group-decoration");
                    }
                    stack.extend(node.children.iter().rev().copied());
                }
                BoxKind::Text
                    if node
                        .text
                        .as_deref()
                        .is_some_and(|text| text.trim().is_empty()) => {}
                _ => return Err("table-structure"),
            }
            if rows.len() > 512 {
                return Err("table-row-bound");
            }
        }
        if !anonymous.is_empty() {
            rows.push((None, anonymous));
        }
        Ok(rows)
    }

    // Row groups meet at a single horizontal edge. For solid borders
    // the wider edge wins, with the earlier group winning equal widths.
    fn group_edge(
        &mut self,
        previous: Option<usize>,
        next: Option<usize>,
        x: i64,
        y: i64,
        width: u32,
        commands: &mut Vec<Command>,
    ) -> Result<i64, &'static str> {
        let mut edge = 0;
        let mut winner = None;
        for (index, side) in [(previous, 2), (next, 0)] {
            let Some(index) = index else { continue };
            let node = &self.tree.boxes[index];
            let size = node.style.decor.used_border()[side];
            if size > edge {
                edge = size;
                winner = Some((index, side));
            }
        }
        let Some((index, side)) = winner else {
            return Ok(0);
        };
        let node = &self.tree.boxes[index];
        let color = match node.style.decor.border_color[side] {
            BorderColor::Transparent => return Ok(i64::from(edge)),
            BorderColor::CurrentColor => node.style.color,
            BorderColor::Opaque(c) => c,
        };
        table_fill(
            commands,
            commands.len(),
            x,
            y,
            width,
            i64::from(edge),
            color,
            node.source,
        )?;
        self.stats.fills += 1;
        Ok(i64::from(edge))
    }

    // With uniform solid grid lines, adjacent cells share one strip of
    // ink in each axis. Spans, mixed colours and row decorations still need
    // full border conflict resolution and stay on the general path.
    fn solid_grid(&self, grid: &[Vec<usize>], count: usize) -> Option<(u32, u32)> {
        let first = *grid.iter().find_map(|row| row.first())?;
        let sample = self.tree.boxes[first].style;
        let [top, right, _, left] = sample.decor.used_border();
        if top == 0 || right == 0 || right != left {
            return None;
        }
        let color =
            |cs: crate::computed_style::Computed, side: usize| match cs.decor.border_color[side] {
                BorderColor::CurrentColor => Some(cs.color),
                BorderColor::Opaque(c) => Some(c),
                BorderColor::Transparent => None,
            };
        let ink = color(sample, 0)?;
        for row in grid {
            if !row.is_empty() && row.len() != count {
                return None;
            }
            for &id in row {
                let cs = self.tree.boxes[id].style;
                let [t, r, b, l] = cs.decor.used_border();
                if t != top
                    || b < top
                    || r != right
                    || l != left
                    || (0..4).any(|k| color(cs, k) != Some(ink))
                {
                    return None;
                }
            }
        }
        Some((right, top))
    }

    // In collapsed fixed grids, a vertical track boundary bisects one
    // winning border. Equal solid widths favour the earlier cell in LTR.
    fn shared_edge(&self, left: usize, right: usize) -> (usize, usize, u32) {
        let a = self.tree.boxes[left].style.decor.used_border()[1];
        let b = self.tree.boxes[right].style.decor.used_border()[3];
        if a >= b {
            (left, 1, a)
        } else {
            (right, 3, b)
        }
    }

    fn track_padding(&self, row: &[usize], n: usize, shared: bool) -> (u32, u32) {
        let cs = self.tree.boxes[row[n]].style;
        let (mut left, mut right) = (cs.padding_left, cs.padding_right);
        if shared {
            let borders = cs.decor.used_border();
            if n > 0 {
                let w = self.shared_edge(row[n - 1], row[n]).2;
                left = left.saturating_sub(borders[3]).saturating_add(w / 2);
            }
            if n + 1 < row.len() {
                let w = self.shared_edge(row[n], row[n + 1]).2;
                right = right
                    .saturating_sub(borders[1])
                    .saturating_add(w.div_ceil(2));
            }
        }
        (left, right)
    }

    fn shared_borders(
        &mut self,
        row: &[usize],
        widths: &[u32],
        mut x: i64,
        y: i64,
        height: i64,
        commands: &mut Vec<Command>,
    ) -> Result<(), &'static str> {
        for (pair, &width) in row.windows(2).zip(widths) {
            x += i64::from(width);
            let (owner, side, w) = self.shared_edge(pair[0], pair[1]);
            if w == 0 {
                continue;
            }
            let node = &self.tree.boxes[owner];
            let color = match node.style.decor.border_color[side] {
                BorderColor::Transparent => continue,
                BorderColor::CurrentColor => node.style.color,
                BorderColor::Opaque(c) => c,
            };
            table_fill(
                commands,
                commands.len(),
                x - i64::from(w.div_ceil(2)),
                y,
                w,
                height,
                color,
                node.source,
            )?;
            self.stats.fills += 1;
        }
        Ok(())
    }

    /// Paints a grid with column spans and empty trailing row slots. Every row shares one
    /// resolved set of intrinsic columns. Table/cell author selectors survive
    /// because the parser sees actual table elements rather than rewritten divs.
    #[allow(clippy::too_many_lines)] // Validate a bounded grid before emitting any cell ink.
    pub(super) fn layout_table(
        &mut self,
        table: usize,
        x: i64,
        top: i64,
        available: u32,
        commands: &mut Vec<Command>,
        origin: (i64, i64),
    ) -> Result<(i64, Option<i64>), &'static str> {
        let mut style = self.tree.boxes[table].style;
        if let (Length::Percent(p), Some(h)) = (style.height, self.containing_height.take()) {
            style.height =
                Length::Px(u32::try_from(u64::from(h) * u64::from(p) / 10000).unwrap_or(u32::MAX));
        }
        if style.height == Length::Auto
            && self.tree.boxes[table].parent.is_some_and(|parent| {
                let s = self.tree.boxes[parent].style;
                matches!(
                    s.display,
                    crate::computed_style::Display::Flex
                        | crate::computed_style::Display::InlineFlex
                ) && matches!(
                    s.page.flex_direction,
                    crate::computed_style::Flow::Column
                        | crate::computed_style::Flow::ColumnReverse
                )
            })
            && style.flex_grow == 0
        {
            style.height = style.flex_basis;
        }
        if !matches!(
            style.positioned.position,
            Position::Static | Position::Absolute | Position::Relative
        ) || style.positioned.hidden
        {
            return Err("table-style");
        }
        if [
            style.padding_top,
            style.padding_right,
            style.padding_bottom,
            style.padding_left,
        ]
        .contains(&crate::computed_style::PADDING_UNREPRESENTABLE)
            || style
                .decor
                .border_style
                .iter()
                .any(|value| !matches!(value, BorderStyle::None | BorderStyle::Solid))
        {
            return Err("table-outer-edges");
        }
        // A positioned table keeps its grid. Resolve the wrapper before
        // measuring tracks and use its origin for positioned descendants.
        let (x, top, origin) = if style.positioned.position == Position::Static {
            (x, top, origin)
        } else {
            let [upper, _, _, left] = style.positioned.offsets;
            let absolute = style.positioned.position == Position::Absolute;
            let x = if left == crate::computed_style::Margin::Auto {
                x
            } else {
                (if absolute { origin.0 } else { x }) + self.margin_px_el(table, left, available)
            };
            let top = if upper == crate::computed_style::Margin::Auto {
                top
            } else {
                (if absolute { origin.1 } else { top }) + self.margin_px_el(table, upper, available)
            };
            (x, top, (x, top))
        };
        let horizontal_edges = style
            .padding_right
            .checked_add(style.padding_left)
            .ok_or("table-outer-edges")?;
        let spacing = if style.border_collapse {
            0
        } else {
            style.border_spacing.min(32)
        };
        let gap = i64::from(spacing);
        let width_edges = horizontal_edges
            .checked_add(2 * spacing)
            .ok_or("table-outer-edges")?;
        let grid_x = x + i64::from(style.padding_left);
        let rows = self.table_rows(table)?;
        let mut grid = Vec::new();
        let mut cells = Vec::new();
        let mut columns = None;
        let mut total_cells = 0_usize;
        for (row, children) in &rows {
            if let Some(id) = row {
                let d = self.tree.boxes[*id].style.decor;
                if d.has_painted_border()
                    && (!style.border_collapse
                        || d.used_border()[0] != 0
                        || d.used_border()[2] != 0
                        || d.border_style
                            .iter()
                            .any(|s| !matches!(s, BorderStyle::None | BorderStyle::Solid)))
                {
                    return Err("table-row-border");
                }
            }
            // A rowspan cannot extend through the end of its row group.
            let ends_group = row.is_some_and(|id| {
                let parent = self.tree.boxes[id].parent;
                parent.is_some_and(|k| {
                    self.tree.boxes[k].kind == BoxKind::TableRowGroup
                        && self.tree.boxes[k]
                            .children
                            .iter()
                            .rev()
                            .find(|&&i| self.tree.boxes[i].kind == BoxKind::TableRow)
                            == Some(&id)
                })
            });
            let mut row_cells = Vec::new();
            for &cell in children {
                let node = &self.tree.boxes[cell];
                if node.kind == BoxKind::Text
                    && node.text.as_deref().is_some_and(|s| s.trim().is_empty())
                {
                    continue;
                }
                if node.kind != BoxKind::TableCell {
                    return Err("table-row-child");
                }
                if node.style.decor.border_style.contains(&BorderStyle::Double) {
                    return Err("table-cell-border-style");
                }
                if [
                    node.style.padding_top,
                    node.style.padding_right,
                    node.style.padding_bottom,
                    node.style.padding_left,
                ]
                .contains(&crate::computed_style::PADDING_UNREPRESENTABLE)
                {
                    return Err("table-cell-padding");
                }
                if (node.table_span.1 != 1 && !ends_group) || !(1..=64).contains(&node.table_span.0)
                {
                    return Err("table-span-not-wired");
                }
                if !matches!(
                    node.style.positioned.position,
                    Position::Static | Position::Relative
                ) || node.style.positioned.hidden
                    || node.style.white_space_pre
                {
                    return Err("table-cell-style");
                }
                row_cells.push(cell);
                total_cells += 1;
                if total_cells > 4096 {
                    return Err("table-cell-bound");
                }
            }
            let count = row_cells.iter().try_fold(0_usize, |count, &cell| {
                count
                    .checked_add(self.tree.boxes[cell].table_span.0 as usize)
                    .filter(|count| *count <= 64)
                    .ok_or("table-column-bound")
            })?;
            // CSS tables may have fewer cells in one row. Missing trailing
            // slots stay empty; later rows can still establish more columns.
            columns = Some(columns.unwrap_or(0).max(count));
            grid.push(row_cells);
        }
        let Some(count) = columns.filter(|count| *count > 0) else {
            if self.tree.boxes[table]
                .children
                .iter()
                .any(|index| self.tree.boxes[*index].kind == BoxKind::TableCaption)
            {
                return Err("table-caption-without-grid");
            }
            let used = |size, edges: u32| match size {
                Length::Px(v)
                    if style.box_sizing == crate::computed_style::BoxSizing::ContentBox =>
                {
                    v.saturating_add(edges)
                }
                Length::Px(v) => v.max(edges),
                _ => edges,
            };
            let width = if matches!(style.width, Length::Percent(_)) {
                available.max(horizontal_edges)
            } else {
                used(style.width, horizontal_edges)
            };
            let height = i64::from(used(
                style.height,
                style.padding_top.saturating_add(style.padding_bottom),
            ));
            if let Some(color) = style.used_background_color() {
                table_fill(
                    commands,
                    commands.len(),
                    x,
                    top,
                    width,
                    height,
                    color,
                    self.tree.boxes[table].source,
                )?;
            }
            self.table_box_border(table, x, top, width, height, commands)?;
            self.table_outer_width = width;
            return Ok((height, None));
        };
        let mut column_boxes = self.column_boxes(table, count)?;
        if style.direction == Direction::Rtl {
            // Tracks are painted left to right. Reverse physical cell order,
            // preserving source nodes, text direction and spans.
            for row in &mut grid {
                let used = row
                    .iter()
                    .map(|&i| self.tree.boxes[i].table_span.0 as usize)
                    .sum::<usize>();
                if used != count {
                    return Err("table-rtl-missing-slots");
                }
                row.reverse();
            }
            for (_, first, end) in &mut column_boxes {
                (*first, *end) = (count - *end, count - *first);
            }
        }
        let mut fixed = vec![false; count];
        for &(id, start, end) in &column_boxes {
            let cs = self.tree.boxes[id].style;
            if let Length::Px(width) = cs.width {
                cells.push(CellIntrinsic {
                    column: start,
                    span: end - start,
                    minimum: width,
                    maximum: width,
                });
                fixed[start..end].fill(true);
            }
        }
        let fixed_layout = style.fixed_table && !matches!(style.width, Length::Auto);
        // Keep the existing full-edge painter for spanning cells, outer
        // borders, and intersections with horizontal rules.
        let shared = fixed_layout
            && style.border_collapse
            && count > 1
            && grid.iter().all(|row| {
                row.len() == count
                    && row.iter().enumerate().all(|(i, &id)| {
                        let [top, right, bottom, left] =
                            self.tree.boxes[id].style.decor.used_border();
                        top == 0
                            && self.tree.boxes[id]
                                .style
                                .decor
                                .border_style
                                .iter()
                                .all(|s| matches!(s, BorderStyle::Solid | BorderStyle::None))
                            && bottom == 0
                            && (i != 0 || left == 0)
                            && (i + 1 != count || right == 0)
                    })
            });
        let solid = if style.border_collapse && !fixed_layout {
            self.solid_grid(&grid, count)
        } else {
            None
        };
        let (overlap_x, overlap_y) = solid.unwrap_or((0, 0));
        for (row_index, row) in grid.iter().enumerate() {
            if fixed_layout && row_index > 0 {
                break;
            }
            let mut column = 0;
            for (n, &cell) in row.iter().enumerate() {
                let cs = self.tree.boxes[cell].style;
                let (mut minimum, mut maximum) = if fixed_layout {
                    (0, 0)
                } else {
                    self.table_intrinsic(cell)?
                };
                let (left, right) = self.track_padding(row, n, shared);
                let edges = left
                    .checked_add(right)
                    .ok_or("table-cell-edges")?
                    .saturating_sub(if n == 0 { 0 } else { overlap_x });
                if !fixed_layout || cs.width != Length::Auto {
                    minimum = minimum.checked_add(edges).ok_or("table-cell-edges")?;
                    maximum = maximum.checked_add(edges).ok_or("table-cell-edges")?;
                }
                let requested = match cs.width {
                    Length::Percent(pct) if fixed_layout => {
                        let base = match style.width {
                            Length::Px(v) => v,
                            _ => available,
                        }
                        .saturating_sub(width_edges);
                        Length::Px(
                            u32::try_from(u64::from(base) * u64::from(pct) / 10000)
                                .map_err(|_| "table-cell-percent-width")?,
                        )
                    }
                    other => other,
                };
                match requested {
                    Length::Px(width) => {
                        if self.tree.boxes[cell].table_span.0 == 1 {
                            fixed[column] = true;
                        }
                        let outer = if cs.box_sizing == crate::computed_style::BoxSizing::BorderBox
                        {
                            width
                        } else {
                            width.checked_add(edges).ok_or("table-cell-edges")?
                        };
                        minimum = minimum.max(outer);
                        maximum = maximum.max(outer);
                    }
                    Length::Auto => {}
                    Length::Percent(_) => return Err("table-cell-percent-width"),
                }
                // CSS 2.2 leaves min-width on table cells undefined. The
                // basic path uses a counted pixel lower-bound extension,
                // never reducing intrinsic or authored width constraints.
                if let Length::Px(width) = cs.min_width {
                    let outer = if cs.box_sizing == crate::computed_style::BoxSizing::BorderBox {
                        width
                    } else {
                        width.checked_add(edges).ok_or("table-cell-edges")?
                    };
                    minimum = minimum.max(outer);
                    maximum = maximum.max(outer);
                    self.stats.approx("table-cell-min-width");
                }
                cells.push(CellIntrinsic {
                    column,
                    span: self.tree.boxes[cell].table_span.0 as usize,
                    minimum,
                    maximum,
                });
                column += self.tree.boxes[cell].table_span.0 as usize;
            }
        }
        let specified = match style.width {
            Length::Auto => None,
            Length::Px(width) => Some(width.saturating_sub(width_edges)),
            Length::Percent(_) if self.table_measure_depth > 0 => None,
            // The ordinary block path has already resolved a percent width into `available`
            // (applying it again squared it: 85% painted as 72%). Only the block-stack path
            // hands the table its container's full width.
            Length::Percent(_) if self.table_stack_depth == 0 => {
                Some(available.saturating_sub(width_edges))
            }
            Length::Percent(value) => Some(
                u32::try_from(u64::from(available) * u64::from(value) / 10000)
                    .map_err(|_| "table-width")?
                    .saturating_sub(width_edges),
            ),
        };
        // A caption contributes its minimum width to the table even if
        // every cell is empty. Its padding and borders belong to the caption.
        for &caption in &self.tree.boxes[table].children {
            let node = &self.tree.boxes[caption];
            if node.kind != BoxKind::TableCaption {
                continue;
            }
            let cs = node.style;
            if !node.children.is_empty() && !self.deep_pure_inline(&node.children) {
                return Err("table-caption-style");
            }
            let minimum = match cs.width {
                Length::Px(w) if cs.box_sizing == crate::computed_style::BoxSizing::BorderBox => w,
                other => {
                    let content = match other {
                        Length::Px(w) => w,
                        _ => self.inline_intrinsic(caption, &node.children)?.0,
                    };
                    content
                        .saturating_add(cs.padding_left)
                        .saturating_add(cs.padding_right)
                }
            };
            let minimum = minimum.saturating_sub(width_edges);
            if minimum > 0 {
                cells.push(CellIntrinsic {
                    column: 0,
                    span: count,
                    minimum,
                    maximum: minimum,
                });
            }
        }
        // Count outer gaps in width_edges and inner gaps in the column grid.
        let columns = size_columns(
            count,
            &cells,
            available.saturating_sub(width_edges),
            specified,
            spacing,
            &fixed,
        )
        .map_err(|_| "table-column-sizing")?;
        if columns.overflows {
            self.stats.approx("table-min-content-overflow");
        }

        let outer_width = columns
            .width
            .checked_add(width_edges)
            .ok_or("table-width")?;
        let mut caption_height = 0;
        let captions: Vec<_> = self.tree.boxes[table]
            .children
            .iter()
            .copied()
            .filter(|index| self.tree.boxes[*index].kind == BoxKind::TableCaption)
            .collect();
        if captions.len() > 1 {
            return Err("table-multiple-captions");
        }
        let mut bottom_caption = None;
        for caption in captions {
            let begin = commands.len();
            let node = &self.tree.boxes[caption];
            let cs = node.style;
            if cs
                .decor
                .border_style
                .iter()
                .any(|style| !matches!(style, BorderStyle::None | BorderStyle::Solid))
                || [
                    cs.padding_top,
                    cs.padding_right,
                    cs.padding_bottom,
                    cs.padding_left,
                ]
                .iter()
                .any(|v| *v == crate::computed_style::PADDING_UNREPRESENTABLE)
                || matches!(cs.width, Length::Percent(_))
                || matches!(cs.height, Length::Percent(_))
                || cs.positioned.position != Position::Static
                || cs.positioned.hidden
                || (!node.children.is_empty() && !self.deep_pure_inline(&node.children))
            {
                return Err("table-caption-style");
            }
            let entry = commands.len();
            let outer_width = match cs.width {
                Length::Px(width)
                    if cs.box_sizing == crate::computed_style::BoxSizing::ContentBox =>
                {
                    width
                        .checked_add(cs.padding_left)
                        .and_then(|v| v.checked_add(cs.padding_right))
                        .ok_or("table-caption-width")?
                }
                Length::Px(width) => width,
                _ => outer_width,
            };
            let inner_width = outer_width
                .checked_sub(cs.padding_left)
                .and_then(|width| width.checked_sub(cs.padding_right))
                .ok_or("table-caption-padding")?;
            caption_height = if node.children.is_empty() {
                0
            } else {
                self.paint_text_block(
                    caption,
                    &node.children,
                    x + i64::from(cs.padding_left),
                    top + i64::from(cs.padding_top),
                    inner_width,
                    commands,
                )?
            } + i64::from(cs.padding_top)
                + i64::from(cs.padding_bottom);
            if let Length::Px(h) = cs.height {
                caption_height = i64::from(h);
                if cs.box_sizing == crate::computed_style::BoxSizing::ContentBox {
                    caption_height += i64::from(cs.padding_top) + i64::from(cs.padding_bottom);
                }
            }
            if let Some(color) = cs.used_background_color() {
                table_fill(
                    commands,
                    entry,
                    x,
                    top,
                    outer_width,
                    caption_height,
                    color,
                    node.source,
                )?;
                self.stats.fills += 1;
            }
            self.table_box_border(caption, x, top, outer_width, caption_height, commands)?;
            if cs.caption_bottom {
                bottom_caption = Some((commands.split_off(begin), caption_height));
                caption_height = 0;
            } else {
                self.stats.approx("table-caption-top");
            }
            self.stats.blocks_painted += 1;
        }
        let top = top + caption_height;
        let entry = commands.len();
        let mut y = top + i64::from(style.padding_top) + gap;
        let mut group_extents: Vec<(usize, i64, i64)> = Vec::new();
        let mut first_row_baseline = None;
        let mut alignment_fallback = false;
        let mut previous_group = None;
        let mut previous_bottom = None;
        for (row_number, row) in grid.iter().enumerate() {
            let group = rows[row_number]
                .0
                .or_else(|| row.first().copied())
                .and_then(|index| self.tree.boxes[index].parent)
                .filter(|index| self.tree.boxes[*index].kind == BoxKind::TableRowGroup);
            if style.border_collapse && group != previous_group {
                y += self.group_edge(previous_group, group, grid_x, y, columns.width, commands)?;
                previous_group = group;
            }
            let boxes = self.tree;
            let relative = |id: usize| {
                use crate::computed_style::{Margin, Position};
                let s = boxes.boxes[id].style.positioned;
                if s.position != Position::Relative {
                    return (0, 0);
                }
                let [top, right, bottom, left] = s.offsets;
                let offset = |a, b| match (a, b) {
                    (Margin::Px(n), _) => i64::from(n),
                    (Margin::Auto, Margin::Px(n)) => -i64::from(n),
                    _ => 0,
                };
                (offset(left, right), offset(top, bottom))
            };
            let row_entry = commands.len();
            let mut cell_x = grid_x + gap;
            // CSS 2.2 17.5.3: an authored row height is a minimum,
            // alongside cell heights and the space needed by their content.
            // Percentage row heights remain undefined here and do not impose
            // a pixel minimum. Anonymous rows have no authored height.
            let mut height =
                rows[row_number]
                    .0
                    .map_or(0, |row| match self.tree.boxes[row].style.height {
                        Length::Px(value) => i64::from(value),
                        _ => 0,
                    });
            if solid.is_some() {
                if row.is_empty() {
                    // Empty tracks add their explicit height between the
                    // two shared edges. Extend the preceding rule across it.
                    if let Some((source, color)) = previous_bottom {
                        table_fill(
                            commands,
                            commands.len(),
                            grid_x,
                            y,
                            columns.width,
                            height,
                            color,
                            source,
                        )?;
                    }
                } else {
                    if previous_bottom.is_some() {
                        y -= i64::from(overlap_y);
                    }
                    let b = &self.tree.boxes[row[0]];
                    previous_bottom = Some((
                        b.source,
                        match b.style.decor.border_color[2] {
                            BorderColor::Opaque(c) => c,
                            _ => b.style.color,
                        },
                    ));
                }
            }
            let mut painted_cells = Vec::new();
            let mut column = 0;
            for (n, &cell) in row.iter().enumerate() {
                let node = &self.tree.boxes[cell];
                let span = node.table_span.0 as usize;
                let width = columns.widths[column..column + span]
                    .iter()
                    .try_fold(spacing * (node.table_span.0 - 1), |width, value| {
                        width.checked_add(*value)
                    })
                    .ok_or("table-cell-width")?;
                column += span;
                let width = if n > 0 && overlap_x > 0 {
                    cell_x -= i64::from(overlap_x);
                    width.checked_add(overlap_x).ok_or("table-cell-width")?
                } else {
                    width
                };
                let cs = node.style;
                let (left, right) = self.track_padding(row, n, shared);
                let inner_width = if fixed_layout {
                    width.saturating_sub(left).saturating_sub(right)
                } else {
                    width
                        .checked_sub(cs.padding_left)
                        .and_then(|value| value.checked_sub(cs.padding_right))
                        .ok_or("table-cell-padding")?
                };
                let mut ink = Vec::new();
                let block_cell =
                    matches!(self.table_inline_children(cell), Err("table-cell-content"));
                let children = if block_cell {
                    Vec::new()
                } else {
                    self.table_inline_children(cell)?
                };
                let mut baseline = None;
                let text_height = if block_cell {
                    // Measure child content without the cell's declared height or decoration.
                    // The row pass owns its background and border, even when content shifts.
                    let outer_capture = self.cell_baseline_capture.take();
                    let capture = self.cell_baseline_stack_admitted(cell);
                    self.cell_baseline_capture = capture.then_some(None);
                    self.table_stack_depth += 1;
                    let cell_origin = if cs.positioned.position == Position::Relative
                        || rows[row_number].0.into_iter().chain(group).any(|id| {
                            self.tree.boxes[id].style.positioned.position == Position::Relative
                        }) {
                        (cell_x, y)
                    } else {
                        origin
                    };
                    let height = self.layout_block_contents(
                        cell,
                        cell_x + i64::from(left) - i64::from(cs.padding_left),
                        y,
                        if shared {
                            inner_width
                                .saturating_add(cs.padding_left)
                                .saturating_add(cs.padding_right)
                        } else {
                            width
                        },
                        &mut ink,
                        cell_origin,
                        true,
                    );
                    self.table_stack_depth -= 1;
                    baseline = self
                        .cell_baseline_capture
                        .take()
                        .flatten()
                        .filter(|value| *value != i64::MIN)
                        .map(|value| value - y);
                    self.cell_baseline_capture = outer_capture;
                    height - i64::from(cs.padding_top) - i64::from(cs.padding_bottom)
                } else if children.is_empty() {
                    0
                } else {
                    let measured = self.paint_text_block_metrics(
                        cell,
                        &children,
                        cell_x + i64::from(left),
                        y + i64::from(cs.padding_top),
                        inner_width,
                        &mut ink,
                    )?;
                    baseline = measured.1.map(|v| v + i64::from(cs.padding_top));
                    measured.0
                };
                let natural =
                    text_height + i64::from(cs.padding_top) + i64::from(cs.padding_bottom);
                let declared = match cs.height {
                    Length::Px(value) => {
                        let height = i64::from(value);
                        if cs.box_sizing == crate::computed_style::BoxSizing::BorderBox {
                            height
                        } else {
                            height + i64::from(cs.padding_top) + i64::from(cs.padding_bottom)
                        }
                    }
                    _ => 0,
                };
                let minimum = if let Length::Px(value) = cs.min_height {
                    // Like pixel min-width, a disclosed basic extension:
                    // CSS 2.2 does not define min-height on table cells.
                    self.stats.approx("table-cell-min-height");
                    if cs.box_sizing == crate::computed_style::BoxSizing::BorderBox {
                        i64::from(value)
                    } else {
                        i64::from(value) + i64::from(cs.padding_top) + i64::from(cs.padding_bottom)
                    }
                } else {
                    0
                };
                // CSS2.2 17.5.3: a cell without a line box/table row uses
                // its bottom content edge. Only proven empty inline cells;
                // unknown baseline-bearing structures keep their fallback.
                if !block_cell && baseline.is_none() && children.is_empty() {
                    baseline =
                        Some(natural.max(declared).max(minimum) - i64::from(cs.padding_bottom));
                }
                height = height.max(natural.max(declared).max(minimum));
                painted_cells.push((cell, cell_x, width, ink, block_cell, natural, baseline));
                cell_x += i64::from(width) + gap;
            }
            // Inline-content cells expose their actual first-line baseline.
            let row_baseline = painted_cells
                .iter()
                .filter_map(|(cell, _, _, _, _, _, baseline)| {
                    (self.tree.boxes[*cell].style.vertical_align
                        == crate::computed_style::VerticalAlign::Baseline)
                        .then_some(*baseline)
                        .flatten()
                })
                .max();
            if let Some(target) = row_baseline {
                for (cell, _, _, _, _, natural, baseline) in &painted_cells {
                    if self.tree.boxes[*cell].style.vertical_align
                        == crate::computed_style::VerticalAlign::Baseline
                    {
                        if let Some(b) = baseline {
                            height = height.max(natural + target - b);
                        }
                    }
                }
            }
            // Unknown baseline-bearing structures remain a disclosed fallback.
            if painted_cells.iter().any(|(cell, _, _, _, _, _, baseline)| {
                let align = self.tree.boxes[*cell].style.vertical_align;
                align == crate::computed_style::VerticalAlign::Baseline && baseline.is_none()
            }) {
                alignment_fallback = true;
            }
            if row_number == 0
                && !painted_cells.iter().any(|(cell, _, _, _, _, _, baseline)| {
                    self.tree.boxes[*cell].style.vertical_align
                        == crate::computed_style::VerticalAlign::Baseline
                        && baseline.is_none()
                })
            {
                first_row_baseline = row_baseline.map(|b| y + b);
                // CSS2.2: without baseline-aligned cells the row baseline is
                // the bottom content edge of the lowest positioned cell.
                if row_baseline.is_none()
                    && !painted_cells.is_empty()
                    && painted_cells.iter().all(|(cell, _, _, _, _, _, _)| {
                        let cs = self.tree.boxes[*cell].style;
                        cs.height == Length::Auto && cs.min_height == Length::Auto
                    })
                {
                    first_row_baseline = painted_cells
                        .iter()
                        .map(|(cell, _, _, _, _, natural, _)| {
                            let cs = self.tree.boxes[*cell].style;
                            let dy = match cs.vertical_align {
                                crate::computed_style::VerticalAlign::Middle => {
                                    (height - natural).max(0) / 2
                                }
                                crate::computed_style::VerticalAlign::Bottom => {
                                    (height - natural).max(0)
                                }
                                _ => 0,
                            };
                            y + natural + dy - i64::from(cs.padding_bottom)
                        })
                        .max();
                }
            }
            for (cell, cell_x, width, mut ink, _block_cell, natural, baseline) in painted_cells {
                let cell_entry = commands.len();
                let align = self.tree.boxes[cell].style.vertical_align;
                let dy = match align {
                    crate::computed_style::VerticalAlign::Middle => (height - natural).max(0) / 2,
                    crate::computed_style::VerticalAlign::Bottom => (height - natural).max(0),
                    crate::computed_style::VerticalAlign::Baseline => row_baseline
                        .zip(baseline)
                        .map_or(0, |(target, b)| (target - b).max(0)),
                    crate::computed_style::VerticalAlign::Top => 0,
                };
                if dy > 0 {
                    shift_commands(&mut ink, dy)?;
                }
                if let Some(color) = self.tree.boxes[cell].style.used_background_color() {
                    table_fill(
                        commands,
                        commands.len(),
                        cell_x,
                        y,
                        width,
                        height,
                        color,
                        self.tree.boxes[cell].source,
                    )?;
                    self.stats.fills += 1;
                }
                let cs = self.tree.boxes[cell].style;
                if cs.decor.image != 0 {
                    commands.push(Command::BgImage {
                        area: crate::display_list::Rect {
                            x: i32::try_from(cell_x).map_err(|_| "table-cell-position")?,
                            y: i32::try_from(y).map_err(|_| "table-cell-position")?,
                            width,
                            height: u32::try_from(height).map_err(|_| "table-cell-height")?,
                        },
                        spec: cs.decor.bg,
                        source: crate::display_list::Source {
                            node: self.tree.boxes[cell].source,
                            action: None,
                            text_range: None,
                        },
                    });
                    self.stats.approx("background-image-placed");
                }
                if !shared {
                    self.table_box_border(cell, cell_x, y, width, height, commands)?;
                }
                commands.extend(ink);
                let (dx, dy) = relative(cell);
                if dx != 0 || dy != 0 {
                    move_commands(&mut commands[cell_entry..], dx, dy)?;
                }
                self.stats.blocks_painted += 1;
            }
            if shared {
                self.shared_borders(row, &columns.widths, grid_x, y, height, commands)?;
            }
            if let Some((row, color)) = rows[row_number].0.and_then(|row| {
                self.tree.boxes[row]
                    .style
                    .used_background_color()
                    .map(|color| (row, color))
            }) {
                table_fill(
                    commands,
                    row_entry,
                    grid_x + gap,
                    y,
                    columns.width,
                    height,
                    color,
                    self.tree.boxes[row].source,
                )?;
            }
            if let Some(id) = rows[row_number].0 {
                let d = self.tree.boxes[id].style.decor;
                if d.has_painted_border() {
                    let [_, right, _, left] = d.used_border();
                    self.table_box_border(
                        id,
                        grid_x,
                        y,
                        columns.width.max(left.saturating_add(right)),
                        height,
                        commands,
                    )?;
                }
            }
            for id in [rows[row_number].0, group].into_iter().flatten() {
                let (dx, dy) = relative(id);
                if dx != 0 || dy != 0 {
                    move_commands(&mut commands[row_entry..], dx, dy)?;
                }
            }
            // Row-group backgrounds are a layer below row and cell paint.
            // Include internal row spacing, excluding the gap to the next
            // group. Anonymous rows use their first cell's parent.
            if let Some(group) = group {
                if let Some((_, _, bottom)) = group_extents.last_mut().filter(|v| v.0 == group) {
                    *bottom = y + height;
                } else {
                    group_extents.push((group, y, y + height));
                }
            }
            y += height + gap;
        }
        if previous_group.is_some() {
            y += self.group_edge(previous_group, None, grid_x, y, columns.width, commands)?;
        }
        for (group, group_top, group_bottom) in group_extents.into_iter().rev() {
            let node = &self.tree.boxes[group];
            if let Some(color) = node.style.used_background_color() {
                let [top, _, _, left] = node.style.positioned.offsets;
                let delta = |m| match m {
                    crate::computed_style::Margin::Px(n)
                        if node.style.positioned.position
                            == crate::computed_style::Position::Relative =>
                    {
                        i64::from(n)
                    }
                    _ => 0,
                };
                table_fill(
                    commands,
                    entry,
                    grid_x + gap + delta(left),
                    group_top + delta(top),
                    columns.width,
                    group_bottom - group_top,
                    color,
                    node.source,
                )?;
                self.stats.fills += 1;
            }
        }
        // Insert below the row-group layer. The grid has a maximum of 64
        // tracks so column spans cannot grow with the document size.
        for &(id, start, end) in column_boxes.iter().rev() {
            let node = &self.tree.boxes[id];
            let dx = columns.widths[..start].iter().sum::<u32>()
                + spacing * u32::try_from(start).unwrap_or(0);
            let width = columns.widths[start..end].iter().sum::<u32>()
                + spacing * u32::try_from(end - start - 1).unwrap_or(0);
            let cx = grid_x + gap + i64::from(dx);
            let cy = top + i64::from(style.padding_top) + gap;
            let height = (y - gap - cy).max(0);
            if let Some(color) = node.style.used_background_color() {
                table_fill(commands, entry, cx, cy, width, height, color, node.source)?;
                self.stats.fills += 1;
            }
            if style.border_collapse && node.style.decor.has_painted_border() {
                let [_, right, _, left] = node.style.decor.used_border();
                self.table_box_border(
                    id,
                    cx,
                    cy,
                    width.max(left.saturating_add(right)),
                    height,
                    commands,
                )?;
            }
        }
        y += i64::from(style.padding_bottom);
        let outer_width = columns
            .width
            .checked_add(width_edges)
            .ok_or("table-width")?;
        if let Some(color) = style.used_background_color() {
            table_fill(
                commands,
                entry,
                x,
                top,
                outer_width,
                y - top,
                color,
                self.tree.boxes[table].source,
            )?;
        }
        if alignment_fallback {
            self.stats.approx("table-cell-top-align");
        }
        self.table_box_border(table, x, top, outer_width, y - top, commands)?;
        self.stats.blocks_painted += 1;
        self.table_outer_width = outer_width;
        if let Some((mut ink, height)) = bottom_caption {
            shift_commands(&mut ink, y - top)?;
            commands.extend(ink);
            caption_height = height;
        }
        Ok((y - top + caption_height, first_row_baseline))
    }

    #[allow(clippy::too_many_arguments)]
    fn table_box_border(
        &mut self,
        cell: usize,
        x: i64,
        y: i64,
        width: u32,
        height: i64,
        commands: &mut Vec<Command>,
    ) -> Result<(), &'static str> {
        let node = &self.tree.boxes[cell];
        let [top, right, bottom, left] = node.style.decor.used_border();
        let horizontal = i64::from(left) + i64::from(right);
        let vertical = i64::from(top) + i64::from(bottom);
        if horizontal > i64::from(width) || vertical > height {
            return Err("table-cell-border-size");
        }
        // Box-tree padding already includes border widths. Paint inside that
        // reserved edge, not outward into the neighbouring cell's spacing.
        for (side, bx, by, bw, bh) in [
            (0, x, y, width, i64::from(top)),
            (1, x + i64::from(width - right), y, right, height),
            (
                2,
                x,
                y + height - i64::from(bottom),
                width,
                i64::from(bottom),
            ),
            (3, x, y, left, height),
        ] {
            let color = match node.style.decor.border_color[side] {
                BorderColor::Transparent => continue,
                BorderColor::CurrentColor => node.style.color,
                BorderColor::Opaque(color) => color,
            };
            if bw == 0 || bh <= 0 {
                continue;
            }
            let horizontal = side % 2 == 0;
            let (length, thickness) = if horizontal {
                (i64::from(bw), bh)
            } else {
                (bh, i64::from(bw))
            };
            let segment = match node.style.decor.border_style[side] {
                BorderStyle::Dashed => (3 * thickness).min(length),
                BorderStyle::Dotted => thickness.min(length),
                _ => length,
            };
            let count = (1 + length / (2 * segment)).min(128);
            if commands
                .len()
                .saturating_add(usize::try_from(count).unwrap_or(128))
                > 65_536
            {
                return Err("table-border-segments");
            }
            for part in 0..count {
                let start = part * (length - segment) / (count - 1).max(1);
                let (px, py, w, h) = if horizontal {
                    (
                        bx + start,
                        by,
                        u32::try_from(segment).map_err(|_| "table-border-size")?,
                        bh,
                    )
                } else {
                    (bx, by + start, bw, segment)
                };
                table_fill(commands, commands.len(), px, py, w, h, color, node.source)?;
                self.stats.fills += 1;
            }
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn table_fill(
    commands: &mut Vec<Command>,
    at: usize,
    x: i64,
    y: i64,
    width: u32,
    height: i64,
    color: u32,
    node: Option<usize>,
) -> Result<(), &'static str> {
    if height <= 0 || width == 0 {
        return Ok(());
    }
    commands.insert(
        at,
        Command::Fill {
            rect: Rect {
                x: i32::try_from(x).map_err(|_| "table-x")?,
                y: i32::try_from(y).map_err(|_| "table-y")?,
                width,
                height: u32::try_from(height).map_err(|_| "table-height")?,
            },
            color: rgb(color),
            source: Source {
                node,
                action: None,
                text_range: None,
            },
        },
    );
    Ok(())
}

fn shift_commands(ink: &mut [Command], dy: i64) -> Result<(), &'static str> {
    move_commands(ink, 0, dy)
}

pub(super) fn move_commands(ink: &mut [Command], dx: i64, dy: i64) -> Result<(), &'static str> {
    for command in ink {
        let shift = |r: &mut crate::display_list::Rect| -> Result<(), &'static str> {
            r.x =
                i32::try_from(i64::from(r.x) + dx).map_err(|_| "table-cell-horizontal-overflow")?;
            r.y = i32::try_from(i64::from(r.y) + dy).map_err(|_| "table-cell-vertical-overflow")?;
            Ok(())
        };
        match command {
            Command::Fill { rect, .. } | Command::PushClip(rect) => shift(rect)?,
            Command::BgImage { area, .. } => shift(area)?,
            Command::GlyphRun { bounds, layout, .. } => {
                shift(bounds)?;
                shift(layout)?;
            }
            Command::PopClip => {}
        }
    }
    Ok(())
}
