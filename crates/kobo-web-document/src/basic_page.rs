//! BASIC MODE (experimental, private, unadopted): a partial, best-effort page
//! painter for the resumption's "basic working browser first" track. Unlike
//! every `css_text_page` entry this NEVER proves a complete page: it paints
//! the boxes it can measure in normal flow, SKIPS and counts everything it
//! cannot, and returns the skip census with the list. A `PartialStats` with
//! any nonzero skip count means the image is a PARTIAL render - never present
//! one as complete or as Chrome parity. All exact painters and gates are
//! unchanged; this module shares only their measured primitives.
//!
//! Documented approximations (each counted in stats when used):
//! - bounded normal-flow margin collapsing,
//! - diagnostic (floored) percentage widths from `WidthPass`,
//! - `font_size == 0` (fractional-em refusals) falls back to the nearest
//!   nonzero ancestor size, else 16px,
//! - box backgrounds use the reserved border box; rounded corners are unmodelled,
//! - floats, positioned boxes, flex subtrees and replaced content are skipped,
//! - Page view uses a source-preserving scalar line breaker; complex-script
//!   shaping and bidi are not implemented. Missing glyphs draw placeholders.
//!
//! Bounds: node visits are capped (`MAX_VISITS`); emitted commands are NOT
//! display-list budgeted - the caller replays the command vec into bounded
//! display lists (e.g. per strip) for rasterization. `output_truncated` is
//! set only when the visit cap stops the walk.

use std::collections::{BTreeMap, BTreeSet};

use crate::box_tree::{BoxKind, BoxTree, WidthPass};
use crate::computed_style::{Length, Margin};
use crate::css_text_page::FontProvider;
use crate::display_list::{Command, Rect, Rgb, Source};

// Unresolved relative padding must never become a pixel width.
fn pad_or_zero(px: u32) -> u32 {
    match px {
        crate::computed_style::PADDING_UNREPRESENTABLE => 0,
        value => value,
    }
}

fn inline_background(bg: u32, style: &crate::computed_style::Computed) -> (u32, u32, u32) {
    (
        bg,
        pad_or_zero(style.padding_left),
        pad_or_zero(style.padding_right),
    )
}

#[path = "basic_effects.rs"]
mod effects;
#[path = "basic_table.rs"]
mod table;
#[path = "basic_tracks.rs"]
mod tracks;

const MAX_VISITS: usize = 200_000;
/// Deepest flex-row nesting that still measures its items for cross-axis
/// alignment. Beyond it rows paint top-aligned without stretch or
/// centring (counted), keeping alignment work bounded at any depth.
const MAX_FLEX_MEASURE_DEPTH: usize = 8;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PartialStats {
    pub skips: BTreeMap<&'static str, usize>,
    pub approximations: BTreeMap<&'static str, usize>,
    pub blocks_painted: usize,
    pub text_blocks_painted: usize,
    pub glyph_runs: usize,
    pub fills: usize,
    pub output_truncated: bool,
    /// The intake style/box tree was itself truncated (sheet supply, match
    /// work, retained nodes): the render is partial by construction.
    pub intake_truncated: bool,
}

impl PartialStats {
    fn skip(&mut self, kind: &'static str) {
        *self.skips.entry(kind).or_insert(0) += 1;
    }
    fn approx(&mut self, kind: &'static str) {
        *self.approximations.entry(kind).or_insert(0) += 1;
    }
    /// True when nothing was skipped (the render may still carry the named
    /// approximations above - report them either way).
    ///
    /// An intake tree that was itself truncated is partial by construction: the
    /// paint loop never saw the blocks that were cut, so it has no skip to
    /// record and an empty `skips` map is not evidence of a complete render.
    #[must_use]
    pub fn complete(&self) -> bool {
        self.skips.is_empty() && !self.output_truncated && !self.intake_truncated
    }
}

pub(crate) fn rgb(color: u32) -> Rgb {
    Rgb(
        ((color >> 16) & 255) as u8,
        ((color >> 8) & 255) as u8,
        (color & 255) as u8,
    )
}

#[derive(Default)]
struct WrappedColumns {
    height: u32,
    row_gap: u32,
    column_gap: u32,
    used: u32,
    current: u32,
    completed: u32,
}

impl WrappedColumns {
    fn new(style: &crate::computed_style::Computed) -> Option<Self> {
        use crate::computed_style::{Flow, Wrap};
        let Length::Px(height) = style.height else {
            return None;
        };
        if !matches!(
            style.page.flex_direction,
            Flow::Column | Flow::ColumnReverse
        ) || style.page.flex_wrap == Wrap::NoWrap
        {
            return None;
        }
        let gap = |v| if let Length::Px(n) = v { n } else { 0 };
        Some(Self {
            height,
            row_gap: gap(style.page.row_gap),
            column_gap: gap(style.column_gap),
            ..Self::default()
        })
    }

    fn push(mut self, item: &crate::computed_style::Computed, width: u32) -> Option<Self> {
        let Length::Px(mut h) = item.height else {
            return None;
        };
        if item.box_sizing == crate::computed_style::BoxSizing::ContentBox {
            h = h
                .saturating_add(pad_or_zero(item.padding_top))
                .saturating_add(pad_or_zero(item.padding_bottom));
        }
        for margin in [item.margin_top, item.margin_bottom] {
            if let Margin::Px(m) = margin {
                h = h.saturating_add_signed(m);
            }
        }
        if self.used > 0 {
            self.used = self.used.saturating_add(self.row_gap);
            if self.used.saturating_add(h) > self.height {
                self.completed = self
                    .completed
                    .saturating_add(self.current)
                    .saturating_add(self.column_gap);
                self.used = 0;
                self.current = 0;
            }
        }
        self.used = self.used.saturating_add(h);
        self.current = self.current.max(width);
        Some(self)
    }
}

struct Painter<'a, F: FontProvider> {
    tree: &'a BoxTree,
    font: &'a F,
    font_sans: Option<&'a F>,
    font_mono: Option<&'a F>,
    widths: WidthPass,
    stats: PartialStats,
    visits: usize,
    border_segments: usize,
    table_stack_depth: usize,
    /// Outer width of the table `layout_table` laid out last, read by nested-table measurement.
    table_outer_width: u32,
    /// Nesting depth of dry-run table measurements, and whether percent widths act as auto.
    table_measure_depth: usize,
    viewport_w: i64,
    viewport_h: Option<u32>,
    /// Cross-axis stretch hint for the next flex item laid out: the row's
    /// measured height. Consumed by that item's own background only.
    flex_stretch_bg: Option<i64>,
    containing_height: Option<u32>,
    /// Flex rows currently inside an alignment measurement pass.
    flex_measure_depth: usize,
    /// Rows that skipped alignment measurement for nesting too deep,
    /// as box indices (deduplicated: a deep row is visited by several
    /// measurement passes but skips once). Kept outside `PartialStats`
    /// because the skips happen inside rolled-back measurement passes;
    /// folded into the stats once, at the top level after layout.
    measure_depth_skips: std::collections::HashSet<usize>,
    /// Measured flex item heights keyed by (box, content width): one box
    /// is measured at most once per width per page, so alignment
    /// measurement stays linear in page size instead of multiplying
    /// down nested rows.
    measure_cache: std::collections::HashMap<(usize, u32), i64>,
    /// Scoped first-line baseline capture for admitted normal-flow cell stacks.
    #[expect(
        clippy::option_option,
        reason = "An unavailable result and a known absence have different meanings here."
    )]
    cell_baseline_capture: Option<Option<i64>>,
}

impl<'a, F: FontProvider> Painter<'a, F> {
    /// Family choice for a block's text (BASIC lane): generic families
    /// map to the supplied sans/mono faces, everything else stays on the
    /// default serif face. Inline-level family mixing inside one block
    /// flattens to the block family (disclosed approximation).
    fn face_for(&mut self, index: usize) -> &'a F {
        match self.tree.boxes[index].style.font_family {
            Some(crate::computed_style::GenericFamily::SansSerif) => {
                if let Some(f) = self.font_sans {
                    self.stats.approx("font-family-sans");
                    return f;
                }
                self.font
            }
            Some(crate::computed_style::GenericFamily::Monospace) => {
                if let Some(f) = self.font_mono {
                    self.stats.approx("font-family-mono");
                    return f;
                }
                self.font
            }
            _ => self.font,
        }
    }
}

impl<F: FontProvider> Painter<'_, F> {
    #[allow(clippy::wrong_self_convention)]
    fn font_size(&self, index: usize) -> u32 {
        let mut i = Some(index);
        while let Some(current) = i {
            let size = self.tree.boxes[current].style.font_size;
            if size != 0 {
                if current != index {
                    // counted once per text block by the caller
                    return size;
                }
                return size;
            }
            i = self.tree.boxes[current].parent;
        }
        16
    }

    // Collapse the leading margin through ordinary in-flow blocks. Padding,
    // borders, intervening inline content and formatting contexts stop the chain.
    fn adjoining_first(&self, index: usize) -> Option<usize> {
        use crate::computed_style::{Clear, Float, Position};
        let node = &self.tree.boxes[index];
        let normal = |n: &crate::box_tree::CssBox| {
            n.kind == BoxKind::Block
                && n.style.positioned.float == Float::None
                && matches!(
                    n.style.positioned.position,
                    Position::Static | Position::Relative
                )
                && n.style.positioned.clear == Clear::None
        };
        if !normal(node)
            || node.style.padding_top != 0
            || node.style.overflow_hidden
            || !node
                .parent
                .is_some_and(|p| self.tree.boxes[p].kind == BoxKind::Block)
        {
            return None;
        }
        let &first = node.children.iter().find(|&&c| {
            let b = &self.tree.boxes[c];
            let blank = |node: &crate::box_tree::CssBox| {
                node.kind == BoxKind::Text
                    && node
                        .text
                        .as_deref()
                        .is_some_and(|t| t.bytes().all(|x| x.is_ascii_whitespace()))
            };
            !(blank(b)
                || (b.kind == BoxKind::AnonymousBlock
                    && b.children.iter().all(|&id| blank(&self.tree.boxes[id]))))
        })?;
        // An empty auto-height child can also adjoin the next sibling.
        // Leave it to sibling layout instead of moving just its top edge.
        let child = &self.tree.boxes[first];
        if node.style.page.column_count > 0
            || node.style.page.column_width > 0
            || child.style.page.column_span
        {
            return None;
        }
        ((normal(child)
            || (child.kind == BoxKind::Flex
                && child.outer == crate::computed_style::Outer::Block
                && child.style.positioned.position == Position::Static
                && child.style.positioned.float == Float::None))
            && (!child.children.is_empty()
                || child.style.padding_top != 0
                || matches!(child.style.height, Length::Px(h) if h > 0)))
        .then_some(first)
    }

    fn leading_margin(&mut self, mut index: usize, width: u32, previous: i64) -> i64 {
        let (mut positive, mut negative) = (previous.max(0), previous.min(0));
        loop {
            let m = self.margin_px(self.tree.boxes[index].style.margin_top, width);
            positive = positive.max(m);
            negative = negative.min(m);
            let Some(next) = self.adjoining_first(index) else {
                break;
            };
            index = next;
        }
        positive + negative
    }

    fn margin_px(&mut self, margin: Margin, containing: u32) -> i64 {
        match margin {
            Margin::Px(v) => i64::from(v),
            Margin::Subpixel(v) => (i64::from(v) + 32).div_euclid(64),
            Margin::Percent(p) => {
                self.stats.approx("margin-percent-floored");
                (i64::from(containing) * i64::from(p)) / 10_000
            }
            Margin::Auto | Margin::Em(_) => {
                self.stats.approx("margin-zeroed");
                0
            }
        }
    }

    /// Margin resolution that knows the owning element: em margins
    /// resolve against its computed font size, but only on an exact
    /// integer pixel product (the `Margin::Em` contract); anything else
    /// stays zeroed and counted. Auto margins are the caller's problem
    /// (they need the used width), so they stay zeroed here.
    fn margin_px_el(&mut self, el: usize, margin: Margin, containing: u32) -> i64 {
        if let Margin::Em(units) = margin {
            let fs = i64::from(self.font_size(el));
            let product = i64::from(units) * fs;
            if product % 10_000 == 0 {
                return product / 10_000;
            }
        }
        self.margin_px(margin, containing)
    }

    /// Horizontal geometry of a normal-flow block child per the engine's
    /// restricted CSS 2.2 §10.3.3 resolver, with the one extension the
    /// resolver refuses: a `max-width` cap, applied by re-running with
    /// the cap as the used width so auto margins split the leftover
    /// (`.mw7.center` and friends). Returns (`margin_left`, `layout_width`,
    /// `margin_right`) where `layout_width` is the border-box width the
    /// painter expects (content + padding + border).
    fn block_child_hgeom(&mut self, child: usize, containing: u32) -> (i64, u32, i64) {
        let cstyle = self.tree.boxes[child].style;
        let left_edge = pad_or_zero(cstyle.padding_left);
        let right_edge = pad_or_zero(cstyle.padding_right);
        let margin = |s: &mut Self, m: Margin| -> Option<i64> {
            match m {
                Margin::Auto => None,
                other => Some(s.margin_px_el(child, other, containing)),
            }
        };
        let ml = margin(self, cstyle.margin_left);
        let mr = margin(self, cstyle.margin_right);
        let as_content = |length: Length| match (cstyle.box_sizing, length) {
            // Table widths include the separated border box. Resolve
            // percentage sizes once, then account for the reserved edges
            // just as for pixel lengths. Otherwise a full-width grid
            // overflows its containing block by both borders.
            (_, Length::Percent(value))
                if self.tree.boxes[child].kind == BoxKind::Table
                    || cstyle.box_sizing == crate::computed_style::BoxSizing::BorderBox =>
            {
                let outer = u32::try_from(u64::from(containing) * u64::from(value) / 10000)
                    .unwrap_or(u32::MAX);
                Length::Px(outer.saturating_sub(left_edge).saturating_sub(right_edge))
            }
            (crate::computed_style::BoxSizing::BorderBox, Length::Px(px)) => {
                Length::Px(px.saturating_sub(left_edge).saturating_sub(right_edge))
            }
            _ => length,
        };
        let (geom, capped) = capped_block_width(
            as_content(cstyle.width),
            as_content(cstyle.max_width),
            containing,
            left_edge,
            right_edge,
            ml,
            mr,
        );
        if capped {
            self.stats.approx("max-width-capped");
        }
        if (matches!(cstyle.margin_left, Margin::Auto)
            || matches!(cstyle.margin_right, Margin::Auto))
            && (geom.margin_left != 0 || geom.margin_right != 0)
        {
            self.stats.approx("margin-auto-resolved");
        }
        (
            geom.margin_left,
            geom.content + left_edge + right_edge,
            geom.margin_right,
        )
    }

    // Measure bounded intrinsic contributions of block and atomic inline
    // children. A missing measurement leaves normal width resolution intact.
    fn intrinsic_edges(
        &mut self,
        index: usize,
        space: u32,
        depth: u8,
        fuel: &mut usize,
    ) -> Option<(u32, u32)> {
        use crate::computed_style::{Float, Position};
        if depth == 0 || self.tree.boxes[index].children.len() > *fuel {
            return None;
        }
        *fuel -= self.tree.boxes[index].children.len();
        let node = &self.tree.boxes[index];
        let mut min = 0u32;
        let mut max = 0u32;
        let mut row = 0u32;
        // A wrapping column flexbox can have several tracks, each as
        // wide as its widest item. Keep min-content at one track.
        let mut columns = (node.kind == BoxKind::Flex)
            .then(|| WrappedColumns::new(&node.style))
            .flatten();
        for &child in &node.children {
            let b = &self.tree.boxes[child];
            let s = b.style;
            if matches!(s.positioned.position, Position::Absolute | Position::Fixed) {
                continue;
            }
            if b.kind == BoxKind::Text && b.text.as_deref().is_none_or(|s| s.trim().is_empty()) {
                continue;
            }
            let atomic = matches!(
                b.kind,
                BoxKind::InlineBlock | BoxKind::Inline | BoxKind::Text
            ) || s.positioned.float != Float::None;
            let edges = pad_or_zero(s.padding_left).saturating_add(pad_or_zero(s.padding_right));
            let (mut lo, mut hi) = match s.width {
                Length::Px(w) if !s.page.fit_width && b.kind != BoxKind::Text => (w, w),
                _ if b.kind == BoxKind::Text => {
                    let w = u32::try_from(self.estimate_text_width(child, s.font_size)).ok()?;
                    (w, w)
                }
                _ => self.intrinsic_edges(child, space, depth - 1, fuel)?,
            };
            let margins = self.margin_px_el(child, s.margin_left, space)
                + self.margin_px_el(child, s.margin_right, space);
            let adjust = |w: u32| {
                u32::try_from((i64::from(w) + i64::from(edges) + margins).max(0))
                    .unwrap_or(u32::MAX)
            };
            lo = adjust(lo);
            hi = adjust(hi);
            if s.page.fit_width {
                if let Length::Px(limit) = s.width {
                    hi = limit.clamp(lo, hi.max(lo));
                    lo = hi;
                } else {
                    hi = lo;
                }
            }
            if s.page.column_width > 0 {
                let n = u32::from(s.page.column_width);
                lo = lo.min(n);
                hi = hi.min(n);
            }
            if s.page.column_count > 1 {
                let n = u32::from(s.page.column_count);
                let gap = if let Length::Px(g) = s.column_gap {
                    g
                } else {
                    s.font_size
                };
                let multi = |w: u32| {
                    w.saturating_mul(n)
                        .saturating_add(gap.saturating_mul(n - 1))
                };
                lo = multi(lo);
                hi = multi(hi);
            }
            min = min.max(lo);
            columns = columns.and_then(|c| c.push(&s, hi));
            if atomic {
                row = row.saturating_add(hi);
            } else {
                max = max.max(row).max(hi);
                row = 0;
            }
        }
        if let Some(c) = columns {
            max = max.max(c.completed.saturating_add(c.current));
        }
        Some((min, max.max(row)))
    }

    fn prepend_marker(
        &self,
        index: usize,
        size: u32,
        runs: &mut Vec<crate::basic_text_paint::Run>,
    ) {
        let node = &self.tree.boxes[index];
        if self.tree.boxes[index].kind == BoxKind::ListItem
            && !self.tree.boxes[index].style.list_style_none
        {
            if self
                .tree
                .page_list_markers
                .get(&index)
                .is_some_and(|s| s.starts_with(['▼', '▶', '○', '▪']))
            {
                return;
            }
            if runs.is_empty()
                || runs
                    .first()
                    .is_some_and(|r| crate::basic_text_paint::empty_inline(r).is_some())
            {
                runs.insert(
                    0,
                    (
                        String::new(),
                        false,
                        node.style.color,
                        size,
                        false,
                        false,
                        node.source,
                        Vec::new(),
                        None,
                        node.style.font_family,
                    ),
                );
            }
            if let Some(first) = runs.first_mut() {
                first.0.insert_str(
                    0,
                    self.tree
                        .page_list_markers
                        .get(&index)
                        .map_or("• ", String::as_str),
                );
            }
        }
    }

    /// Collect (text, bold) runs for a pure-inline block, tolerating the
    /// tree-level flags the exact collector refuses on. Second return is
    /// true when any leaf colour differs from the block's (v1 flattens them).
    /// Runs carry (text, bold, color). Color is the leaf's own computed
    /// color; the caller maps glyphs back to runs to paint link colors.
    /// Collect runs from a pure-inline child list (Text | Inline only).
    /// `block_color` is the fallback color of the owning block.
    /// Runs as (text, bold, color, `font_size`). A text box's own size,
    /// falling back to its ancestors; 0 is impossible after the fallback.
    #[expect(
        clippy::too_many_lines,
        reason = "One bounded inline walk tracks text, source ranges, bidi scopes and decorations"
    )]
    fn collect_runs_of(
        &mut self,
        children: &[usize],
        block_color: u32,
    ) -> Result<(Vec<crate::basic_text_paint::Run>, bool), &'static str> {
        if children.is_empty() {
            return Err("empty");
        }
        let mut mixed_color = false;
        let mut runs: Vec<crate::basic_text_paint::Run> = Vec::new();
        let mut stack: Vec<usize> = children.iter().rev().copied().collect();
        let mut visited = 0usize;
        // Inline chip gates: count each gated inline once per block paint.
        let mut chip_bordered_seen: std::collections::HashSet<usize> =
            std::collections::HashSet::new();
        let mut chip_nested_seen: std::collections::HashSet<usize> =
            std::collections::HashSet::new();
        while let Some(index) = stack.pop() {
            visited += 1;
            if visited > 4096 || runs.len() >= 4096 {
                return Err("bounded");
            }
            let node = &self.tree.boxes[index];
            if node.style.vertical_align != crate::computed_style::VerticalAlign::Baseline {
                self.stats.approx("inline-vertical-align-unmodelled");
            }
            if node.style.color != block_color {
                mixed_color = true;
            }
            match node.kind {
                BoxKind::Text => {
                    let mut text = node.text.clone().ok_or("no-text")?;
                    // A display:contents ancestor can carry preformatted
                    // text into a normal surrounding block. Preserve forced
                    // breaks even though no separate block owns that style.
                    if node.style.white_space_pre
                        && node
                            .parent
                            .is_some_and(|p| !self.tree.boxes[p].style.white_space_pre)
                        && text.contains('\n')
                    {
                        text = text.replace('\n', "\u{2028}");
                    }
                    let run_size = self.font_size(index);
                    let mut underline = node.style.text_decoration
                        == crate::computed_style::TextDecoration::Underline;
                    let mut scopes = Vec::new();
                    let mut chip_bg: Option<(u32, u32, u32)> = None;
                    let mut chip_refused = false;
                    let mut cloned = node
                        .style
                        .page
                        .operator_shift
                        .map(|_| crate::basic_text_paint::cloned_run(&node.style));
                    let mut parent = node.parent;
                    while let Some(p) = parent {
                        let pnode = &self.tree.boxes[p];
                        let style = pnode.style;
                        if style.unicode_bidi != crate::computed_style::UnicodeBidi::Normal {
                            scopes.push(crate::basic_bidi::Scope {
                                id: p,
                                mode: style.unicode_bidi,
                                direction: style.direction,
                            });
                        }
                        underline |= style.text_decoration
                            == crate::computed_style::TextDecoration::Underline;
                        // A cloned decoration owns its visual fragments. Keep
                        // the fallback for sliced borders and nested backgrounds.
                        if pnode.kind == BoxKind::Inline && pnode.source.is_some() {
                            if style.page.clone_decoration
                                && cloned.is_none()
                                && chip_bg.is_none()
                                && !chip_refused
                            {
                                cloned = Some(crate::basic_text_paint::cloned_run(&style));
                            } else if let Some(bg) = style.used_background_color() {
                                if chip_bg.is_none() && !chip_refused && cloned.is_none() {
                                    if style.decor.has_painted_border() {
                                        chip_refused = true;
                                        chip_bordered_seen.insert(p);
                                    } else {
                                        chip_bg = Some(inline_background(bg, &style));
                                    }
                                } else if chip_bg.is_some() {
                                    chip_nested_seen.insert(p);
                                }
                            }
                        }
                        parent = pnode.parent;
                    }
                    scopes.reverse();
                    runs.push((
                        text,
                        node.style.font_weight >= 600,
                        node.style.color,
                        run_size,
                        node.style.font_style != crate::computed_style::FontStyle::Normal,
                        underline,
                        node.source,
                        scopes,
                        cloned.or_else(|| {
                            chip_bg.map(crate::basic_text_paint::Decoration::Background)
                        }),
                        node.style.font_family,
                    ));
                }
                BoxKind::Inline => {
                    if node.children.is_empty() && node.style.decor.has_painted_border() {
                        runs.push(crate::basic_text_paint::border_run(
                            node,
                            self.font_size(index),
                        ));
                    }
                    for &c in node.children.iter().rev() {
                        stack.push(c);
                    }
                }
                _ => return Err("other-kind"),
            }
        }
        for _ in chip_bordered_seen {
            self.stats.skip("inline-background-bordered");
        }
        for _ in chip_nested_seen {
            self.stats.skip("inline-background-nested");
        }
        if runs.is_empty() {
            return Err("no-runs");
        }
        Ok((runs, mixed_color))
    }

    /// True when every child is Text or Inline (a pure-inline run group).
    /// Shallow: an Inline child with block descendants is still Inline
    /// here; use `deep_pure_inline` where recursion matters.
    /// Unwrapped width of a pure-inline subtree's text at its resolved
    /// font size, or None when it has no measurable text. Used by the
    /// flex-row approximation to size link columns by content.
    fn natural_inline_width(&mut self, index: usize) -> Option<i64> {
        let face = self.face_for(index);
        let mut size = self.tree.boxes[index].style.font_size;
        if size == 0 {
            size = self.font_size(index);
        }
        if size == 0 {
            return None;
        }
        let color = self.tree.boxes[index].style.color;
        let (runs, _) = self
            .collect_runs_of(&self.tree.boxes[index].children, color)
            .ok()?;
        let mut total = 0i64;
        for (text, bold, _, rsize, _, _, _, _, _, _) in &runs {
            let sz = if *rsize == 0 { size } else { *rsize };
            // Estimate only: non-folding text (wiki LRM marks, emoji)
            // and glyphs without an advance charge half an em per char
            // instead of failing the whole measurement.
            for ch in text.chars() {
                total += i64::from(face.advance(ch, sz, *bold).unwrap_or((sz / 2).max(1)));
            }
        }
        if total == 0 {
            None
        } else {
            Some(total + 8)
        }
    }

    /// Short atomic text boxes use the same cluster advances as painting.
    /// Bound extra shaping work for long articles and complex subtrees.
    fn intrinsic_text_width(&mut self, index: usize, size: u32) -> i64 {
        let item = &self.tree.boxes[index];
        if let [only] = item.children.as_slice() {
            if let Some(text) = self.tree.boxes[*only]
                .text
                .as_deref()
                .filter(|v| v.len() <= 256)
            {
                let s = item.style;
                let px = self.font_size(index).clamp(1, 256);
                if let Some(clusters) = self.face_for(index).page_shape(
                    text,
                    px,
                    s.font_weight >= 600,
                    s.font_style != crate::computed_style::FontStyle::Normal,
                ) {
                    return clusters.iter().map(|c| i64::from(c.advance)).sum();
                }
            }
        }
        self.estimate_text_width(index, size)
    }

    /// Deep single-line advance estimate of in-flow text descendants,
    /// used to size nested flex children whose structure is not pure
    /// inline. Absolutely/fixed-positioned subtrees (hover dropdowns)
    /// take no inline space and are skipped. Non-folding text and
    /// missing advances charge half an em.
    fn estimate_text_width(&mut self, index: usize, inherited_size: u32) -> i64 {
        let (kind, size, text, children) = {
            let b = &self.tree.boxes[index];
            if matches!(
                b.style.positioned.position,
                crate::computed_style::Position::Absolute | crate::computed_style::Position::Fixed
            ) {
                return 0;
            }
            let size = if b.style.font_size != 0 {
                b.style.font_size
            } else {
                inherited_size
            };
            (b.kind, size, b.text.clone(), b.children.clone())
        };
        if matches!(kind, BoxKind::Text) {
            let Some(text) = text else { return 0 };
            let size = if size == 0 { 16 } else { size };
            let face = self.face_for(index);
            return text
                .chars()
                .map(|ch| i64::from(face.advance(ch, size, false).unwrap_or((size / 2).max(1))))
                .sum();
        }
        let mut total = 0i64;
        for c in children {
            total += self.estimate_text_width(c, size);
        }
        total
    }

    /// True when the subtree is entirely Text/Inline content.
    fn deep_pure_inline(&self, children: &[usize]) -> bool {
        !children.is_empty()
            && children.iter().all(|&c| {
                let node = &self.tree.boxes[c];
                match node.kind {
                    BoxKind::Text => true,
                    BoxKind::Inline => {
                        node.children.is_empty() || self.deep_pure_inline(&node.children)
                    }
                    _ => false,
                }
            })
    }

    /// Paint one pure-inline text block (or an anonymous inline run group
    /// of a mixed-content block) at (`content_x`, top) with `width`.
    /// `index` supplies the block style (font size, line height, color);
    /// `children` is the run source. Returns the painted height in px.
    fn paint_text_block(
        &mut self,
        index: usize,
        children: &[usize],
        content_x: i64,
        top: i64,
        width: u32,
        list: &mut Vec<Command>,
    ) -> Result<i64, &'static str> {
        self.paint_text_block_metrics(index, children, content_x, top, width, list)
            .map(|v| v.0)
    }

    fn text_background(&self, index: usize) -> u32 {
        let mut ancestor = Some(index);
        let mut background = 0x00ff_ffff;
        while let Some(i) = ancestor {
            if let Some(color) = self.tree.boxes[i].style.used_background_color() {
                background = color;
                break;
            }
            ancestor = self.tree.boxes[i].parent;
        }
        background
    }

    #[allow(
        clippy::too_many_lines,
        reason = "Build a single text block with its marker and font metrics"
    )]
    fn paint_text_block_metrics(
        &mut self,
        index: usize,
        children: &[usize],
        content_x: i64,
        top: i64,
        width: u32,
        list: &mut Vec<Command>,
    ) -> Result<(i64, Option<i64>), &'static str> {
        let face = self.face_for(index);
        let node = &self.tree.boxes[index];
        let size = self.font_size(index).clamp(1, 256);
        let background = self.text_background(index);
        let style = crate::basic_text_paint::Style {
            size,
            indent: self
                .margin_px_el(index, node.style.text_indent, width)
                .clamp(-1_000_000, 1_000_000),
            first_line_color: self
                .tree
                .page_first_line_colors
                .get(&index)
                .filter(|_| {
                    !children.iter().any(|&i| {
                        self.tree.boxes[i].style.positioned.float
                            != crate::computed_style::Float::None
                    })
                })
                .map(|color| (node.style.color, *color)),
            explicit_height: node.style.line_height.is_some()
                || node.style.line_height_number.is_some()
                || node.style.line_height_precise.is_some(),
            line_height: match node.style.used_line_height(size + 4) {
                // A percent or em length whose product is not a whole pixel
                // (1.45em x 15px = 21.75px) computes to `Some(0)`, which also
                // fell back to the natural height. Same rounding, own counter.
                Some(0) if node.style.line_height_centipx.is_some() => {
                    let centi = node.style.line_height_centipx.unwrap_or(0);
                    self.stats.approx("line-height-length-rounded");
                    (centi.saturating_add(50) / 100).max(1)
                }
                Some(height) => height,
                // A unitless multiplier whose product is not a whole pixel
                // (1.6 x 14px = 22.4px) used to fall back to the natural
                // height silently, tightening every line by up to 20%.
                // Round to the nearest whole pixel and count it.
                None => match node.style.line_height_number {
                    Some(number) if node.style.line_height_precise.is_none() => {
                        let product = u64::from(size) * u64::from(number);
                        self.stats.approx("line-height-rounded");
                        u32::try_from((product + 50) / 100).map_or(size + 4, |v| v.max(1))
                    }
                    _ => size + 4,
                },
            },
            align: node.style.text_align,
            align_last: node.style.text_align_last,
            tabular_numbers: self.tabular_numbers(index),
            direction: node.style.direction,
            pre: node.style.white_space_pre,
            background,
        };
        let mut runs = if children.is_empty() && node.kind == BoxKind::ListItem {
            Vec::new()
        } else {
            self.collect_runs_of(children, node.style.color)?.0
        };
        // A zero-width block still has visible overflow and a line box.
        let width = width.max(1);
        let hanging = if node.kind == BoxKind::ListItem
            && node.style.page.outside_marker == Some(true)
            && !node.style.list_style_none
        {
            let mark = self
                .tree
                .page_list_markers
                .get(&index)
                .map_or("• ", String::as_str);
            mark.chars()
                .map(|ch| {
                    self.face_for(index)
                        .page_advance(ch, size, false, false)
                        .unwrap_or(size / 2)
                })
                .sum::<u32>()
                .min(u32::try_from(content_x).unwrap_or(0))
        } else {
            0
        };
        let content_x = content_x - i64::from(hanging);
        let width = width.saturating_add(hanging);
        self.prepend_marker(index, size, &mut runs);
        let (content_x, width) = if let Some(marker) = self
            .tree
            .page_list_markers
            .get(&index)
            .filter(|s| s.starts_with(['▼', '▶', '○', '▪']))
        {
            let marker_width = i64::from((size * 2 / 3).clamp(4, 32));
            let down = marker.starts_with('▼');
            let symbol = marker.starts_with(['○', '▪']);
            let marker_width = if symbol {
                (marker_width / 2).max(4)
            } else {
                marker_width
            };
            for n in 0..marker_width {
                let (dx, dy, w, h) = if symbol {
                    (0, n, marker_width, 1)
                } else if down {
                    (n / 2, n, marker_width - (n / 2) * 2, 1)
                } else {
                    (n, n / 2, 1, marker_width - (n / 2) * 2)
                };
                let left = content_x + dx;
                let y = top + dy + (i64::from(size) - marker_width) / 2 + 2;
                let spans = if marker.starts_with('○') {
                    if n == 0 || n + 1 == marker_width {
                        [(left + 1, left + w - 1), (0, 0)]
                    } else {
                        [(left, left + 1), (left + w - 1, left + w)]
                    }
                } else {
                    [(left, left + w), (0, 0)]
                };
                for (x0, x1) in spans {
                    if let Some(rect) = effects::Edges(x0, y, x1, y + h).rect() {
                        list.push(Command::Fill {
                            rect,
                            color: rgb(node.style.color),
                            source: Source {
                                node: node.source,
                                action: None,
                                text_range: None,
                            },
                        });
                        self.stats.fills += 1;
                    }
                }
            }
            (
                content_x + i64::from(size),
                width.saturating_sub(size).max(1),
            )
        } else {
            (content_x, width)
        };
        let font_sans = self.font_sans;
        let font_mono = self.font_mono;
        let (commands, height, missing, chips, chips_padded, inline_family, first_baseline) =
            crate::basic_text_paint::paint(
                &runs,
                face,
                font_sans,
                font_mono,
                &style,
                (content_x, top),
                width,
            )?;
        if missing > 0 {
            *self
                .stats
                .approximations
                .entry("missing-glyph-placeholder")
                .or_insert(0) += missing;
        }
        for _ in 0..chips {
            self.stats.approx("inline-background");
        }
        for _ in 0..chips_padded {
            self.stats.approx("inline-background-padding");
        }
        for _ in 0..inline_family {
            self.stats.approx("inline-font-family");
        }
        self.stats.fills += usize::try_from(chips).unwrap_or(0);
        self.stats.glyph_runs += commands.len() - usize::try_from(chips).unwrap_or(0);
        self.stats.text_blocks_painted += usize::from(!commands.is_empty());
        list.extend(commands);
        if let (Some(capture), Some(baseline)) = (&mut self.cell_baseline_capture, first_baseline) {
            if capture.is_none() {
                *capture = Some(top + baseline);
            }
        }
        Ok((height, first_baseline))
    }

    // Keep digits aligned by default in HTML and CSS table cells,
    // including anonymous cells created after the cascade.
    fn tabular_numbers(&self, index: usize) -> bool {
        if let Some(requested) = self.tree.boxes[index].style.tabular_numbers {
            return requested;
        }
        let mut at = Some(index);
        while let Some(i) = at {
            let b = &self.tree.boxes[i];
            if b.kind == BoxKind::TableCell {
                return true;
            }
            at = b.parent;
        }
        false
    }

    fn float_pair(&self, a: usize, b: usize, width: u32) -> Option<(usize, usize, u32, bool)> {
        use crate::computed_style::{Float, Position};
        let (float, run) = if self.tree.boxes[a].kind == BoxKind::AnonymousBlock {
            (b, a)
        } else {
            (a, b)
        };
        let node = &self.tree.boxes[float];
        let cs = node.style;
        if node.kind != BoxKind::Block
            || self.tree.boxes[run].kind != BoxKind::AnonymousBlock
            || cs.positioned.float == Float::None
            || cs.positioned.position != Position::Static
            || [
                cs.margin_left,
                cs.margin_right,
                cs.margin_top,
                cs.margin_bottom,
            ]
            .iter()
            .any(|v| *v != Margin::Px(0))
        {
            return None;
        }
        let Length::Px(w) = cs.width else {
            return None;
        };
        let w = if cs.box_sizing == crate::computed_style::BoxSizing::BorderBox {
            w
        } else {
            w.checked_add(cs.padding_left)?
                .checked_add(cs.padding_right)?
        };
        if w == 0
            || w >= width
            || self.tree.boxes[run].children.iter().all(|&i| {
                self.tree.boxes[i]
                    .text
                    .as_ref()
                    .is_some_and(|t| t.trim().is_empty())
            })
        {
            return None;
        }
        Some((float, run, w, cs.positioned.float == Float::Left))
    }

    /// Normal-flow stacking walk. Returns the subtree's vertical extent in px
    /// (content only; caller adds its own padding/margins).
    fn layout_block(
        &mut self,
        index: usize,
        content_x: i64,
        top: i64,
        width: u32,
        list: &mut Vec<Command>,
        abs_origin: (i64, i64),
    ) -> i64 {
        self.visits += 1;
        if self.visits > MAX_VISITS {
            self.stats.output_truncated = true;
            return 0;
        }
        // A flex cross-axis stretch hint applies to exactly this box (the
        // row item), never to anything nested inside it. Table subtrees
        // do not stretch (disclosed by omission, no counter).
        let flex_stretch_bg = self.flex_stretch_bg.take();
        // Commands emitted for this subtree start here; the box's own
        // background is INSERTED at this position once its height is known,
        // so it paints behind all descendants (correct stacking order).
        let node_kind = self.tree.boxes[index].kind;
        if node_kind == BoxKind::Table {
            let entry = list.len();
            let before = self.stats.clone();
            let capture = self.cell_baseline_capture.take();
            let outcome = self.layout_table(index, content_x, top, width, list, abs_origin);
            self.cell_baseline_capture = capture;
            return match outcome {
                Ok((height, baseline)) => {
                    if let Some(capture) = &mut self.cell_baseline_capture {
                        if capture.is_none() {
                            *capture = Some(baseline.unwrap_or(i64::MIN));
                        }
                    }
                    height
                }
                Err(reason) => {
                    if let Some(capture) = &mut self.cell_baseline_capture {
                        if capture.is_none() {
                            *capture = Some(i64::MIN);
                        }
                    }
                    list.truncate(entry);
                    self.stats = before;
                    self.stats.approx("table-stacked-fallback");
                    self.stats.approx(reason);
                    // Keep an auto table compact even if an unsupported span
                    // forces stacked rows. Explicit column sizes take priority.
                    let width = if reason == "table-span-not-wired"
                        && self.tree.boxes[index].style.width == Length::Auto
                    {
                        let size = self.font_size(index);
                        let natural = self.estimate_text_width(index, size);
                        if natural > 0 {
                            width.min(u32::try_from(natural + i64::from(size)).unwrap_or(width))
                        } else {
                            width
                        }
                    } else {
                        width
                    };
                    self.table_stack_depth += 1;
                    let height = self.layout_block_contents(
                        index, content_x, top, width, list, abs_origin, false,
                    );
                    self.table_stack_depth -= 1;
                    height
                }
            };
        }
        self.flex_stretch_bg = flex_stretch_bg;
        self.layout_block_contents(index, content_x, top, width, list, abs_origin, false)
    }

    // content_only separates table-cell content from row-sized cell decoration.
    #[allow(clippy::many_single_char_names, reason = "Coordinates and offsets")]
    #[expect(clippy::too_many_arguments, clippy::too_many_lines)]
    fn layout_block_contents(
        &mut self,
        index: usize,
        content_x: i64,
        top: i64,
        width: u32,
        list: &mut Vec<Command>,
        abs_origin: (i64, i64),
        content_only: bool,
    ) -> i64 {
        let mut bg_insert_at = list.len();
        let entry_len = list.len();
        let segments_before = self.border_segments;
        // The stretch hint this box's flex row parent left for it (if
        // any); consumed here so nested boxes never see it.
        let flex_stretch_bg = self
            .flex_stretch_bg
            .take()
            .filter(|_| !self.tree.boxes[index].style.page.intrinsic_height);
        let node_kind = self.tree.boxes[index].kind;
        let node = &self.tree.boxes[index];
        let mut style = node.style;
        let parent_height = self.containing_height.take();
        if style.page.stretch_height {
            let basis = parent_height.or_else(|| {
                node.parent.and_then(|i| {
                    if let Length::Px(h) = self.tree.boxes[i].style.height {
                        Some(h)
                    } else {
                        None
                    }
                })
            });
            let desired = match style.height {
                Length::Px(h) => Some(h),
                Length::Percent(v) => basis.map(|n| {
                    u32::try_from(u64::from(n) * u64::from(v) / 10000).unwrap_or(u32::MAX)
                }),
                Length::Auto => None,
            };
            if let Some(h) = desired {
                let m = self.margin_px_el(index, style.margin_top, width)
                    + self.margin_px_el(index, style.margin_bottom, width);
                style.height =
                    Length::Px(u32::try_from((i64::from(h) - m).max(0)).unwrap_or(u32::MAX));
                style.box_sizing = crate::computed_style::BoxSizing::BorderBox;
            }
        }
        let (rx, ry) = style.page.aspect_ratio;
        if rx != 0 && ry != 0 && style.height == Length::Auto && style.width != Length::Auto {
            let room = if style.box_sizing == crate::computed_style::BoxSizing::ContentBox {
                width
                    .saturating_sub(pad_or_zero(style.padding_left))
                    .saturating_sub(pad_or_zero(style.padding_right))
            } else {
                width
            };
            style.height = Length::Px(
                u32::try_from(u64::from(room) * u64::from(ry) / u64::from(rx)).unwrap_or(u32::MAX),
            );
        }
        let width = if style.width == Length::Percent(10000) {
            width.saturating_sub(u32::from(style.page.width_deduction))
        } else {
            width
        };
        // Preserve computed dimensions for inheritance. Non-replaced inline
        // boxes ignore them only when establishing their own used size.
        if node_kind == BoxKind::Inline
            && style.positioned.float == crate::computed_style::Float::None
            && matches!(
                style.positioned.position,
                crate::computed_style::Position::Static | crate::computed_style::Position::Relative
            )
        {
            style.height = Length::Auto;
            style.min_height = Length::Auto;
            style.positioned.max_height = Length::Auto;
        }
        if let Length::Percent(percent) = style.height {
            if !crate::computed_style::length_em_unresolved(style.height) {
                if let Some(parent) = node.parent.map(|p| self.tree.boxes[p].style) {
                    if let Some(h) = match parent.height {
                        _ if parent.page.column_row => node
                            .parent
                            .and_then(|i| self.tree.boxes[i].parent)
                            .and_then(|i| match self.tree.boxes[i].style.height {
                                Length::Px(h) => Some(h),
                                _ => None,
                            }),
                        _ if parent.page.stretch_height => parent_height,
                        Length::Px(h) => Some(h),
                        _ => parent_height
                            .filter(|_| parent.display == crate::computed_style::Display::Flex)
                            .or({
                                if let Length::Px(h) = parent.min_height {
                                    Some(h)
                                } else {
                                    None
                                }
                            }),
                    } {
                        let basis =
                            if parent.box_sizing == crate::computed_style::BoxSizing::BorderBox {
                                h.saturating_sub(parent.padding_top)
                                    .saturating_sub(parent.padding_bottom)
                            } else {
                                h
                            };
                        style.height = Length::Px(
                            u32::try_from(u64::from(basis) * u64::from(percent) / 10000)
                                .unwrap_or(u32::MAX)
                                .saturating_sub(u32::from(style.page.height_deduction)),
                        );
                    }
                }
            }
        }
        // visibility:hidden (FL38 ext, inherited): layout runs and flow
        // space is kept, but the subtree emits no paint commands.
        // A box clipped to nothing paints nothing: `overflow:hidden` with a zero used height or
        // width is how MediaWiki's collapsed dropdowns hide their contents (height:0). The engine
        // does not clip, so without this the children paint into the page.
        let clipped_empty = style.overflow_hidden
            && (matches!(style.height, crate::computed_style::Length::Px(0))
                || matches!(style.width, crate::computed_style::Length::Px(0)));
        let hidden = style.positioned.hidden || clipped_empty;
        if style.positioned.hidden {
            self.stats.skip("visibility-hidden");
        } else if clipped_empty {
            self.stats.skip("overflow-clipped-empty");
        }
        if let Some(target) = flex_stretch_bg {
            if (style.height == Length::Auto
                && (node_kind == BoxKind::Flex
                    || style.positioned.position == crate::computed_style::Position::Absolute))
                || node.parent.is_some_and(|id| {
                    self.tree.boxes[id].kind == BoxKind::Flex
                        && matches!(
                            self.tree.boxes[id].style.page.flex_direction,
                            crate::computed_style::Flow::Column
                                | crate::computed_style::Flow::ColumnReverse
                        )
                })
            {
                style.height = Length::Px(target.max(0).try_into().unwrap_or(u32::MAX));
                style.box_sizing = crate::computed_style::BoxSizing::BorderBox;
            }
        }
        let plan = if node_kind == BoxKind::Flex
            && self.deep_pure_inline(&node.children)
            && node
                .children
                .iter()
                .any(|&id| self.tree.boxes[id].text.as_deref() == Some("\u{2028}"))
        {
            None
        } else if node_kind == BoxKind::Flex
            || (node.children.len() > 1
                && node.children.iter().any(|&id| {
                    self.tree.boxes[id].kind == BoxKind::InlineBlock
                        || self.tree.boxes[id].style.display
                            == crate::computed_style::Display::InlineGrid
                        || self.tree.boxes[id].style.positioned.float
                            != crate::computed_style::Float::None
                }))
        {
            self.track_plan(index, width, &style)
        } else {
            None
        };
        let width = plan.as_ref().map_or(width, |v| v.width);
        let mut flex_row = false;
        if matches!(node_kind, BoxKind::InlineBlock) {
            self.stats.approx("inline-block-as-block");
        }
        // Flex-row slot widths, computed up front so a container whose
        // columns would come out too narrow to set text in falls back to
        // the v1 vertical stack instead of refusing every line.
        let gap = match style.column_gap {
            Length::Px(px) => i64::from(px),
            _ => 0,
        };
        let mut flex_slots: Option<(Vec<i64>, i64)> = None;
        if plan.is_none() && matches!(node_kind, BoxKind::Flex) {
            let kids = &self.tree.boxes[index].children;
            // Whitespace-only text children of a flex container wrap into
            // anonymous flex items that are not rendered (CSS Flexbox 1
            // sec 4), so they neither disqualify the row nor take a slot.
            let ws_text = |c: usize| -> bool {
                let b = &self.tree.boxes[c];
                matches!(b.kind, BoxKind::Text)
                    && b.text.as_deref().is_some_and(|t| t.trim().is_empty())
            };
            // Pure-inline inline children (a nav-logo link, an empty
            // wrapper span) blockify as flex items in a real engine, so
            // they are row items measured by content below, not a reason
            // to stack. A bare non-whitespace Text child would need an
            // anonymous item this walker cannot paint, so it still stacks.
            // An all-pure-inline row whose only paint is a decoration
            // (the hamburger span: empty, background:currentColor) is
            // still a row: the decorated child paints through its own
            // background/border below instead of vanishing in a text run.
            let decorated = |c: usize| -> bool {
                let cs = self.tree.boxes[c].style;
                cs.used_background_color().is_some() || cs.decor.has_painted_border()
            };
            let row_eligible = kids.iter().any(|&id| {
                !matches!(
                    self.tree.boxes[id].style.positioned.position,
                    crate::computed_style::Position::Absolute
                        | crate::computed_style::Position::Fixed
                ) && !ws_text(id)
            }) && (gap > 0
                || !self.deep_pure_inline(kids)
                || kids.iter().any(|&c| decorated(c)))
                && kids.iter().all(|&c| {
                    let ck = self.tree.boxes[c].kind;
                    !matches!(ck, BoxKind::Text) || ws_text(c)
                });
            // Children with no text, no image marker, no background and no
            // border paint nothing; giving them a column squeezes the
            // visible siblings, so they are skipped (counted). A real
            // element descendant with its own painted decoration (the
            // hamburger span: empty, background:currentColor) makes its
            // ancestor visible too; anonymous boxes carry the parent's
            // full computed style, so only DOM-sourced boxes count here.
            let visible = |c: usize| -> bool {
                let mut stack = vec![c];
                while let Some(n) = stack.pop() {
                    let b = &self.tree.boxes[n];
                    if matches!(b.kind, BoxKind::Text)
                        && b.text.as_deref().is_some_and(|t| !t.trim().is_empty())
                    {
                        return true;
                    }
                    if b.source.is_some()
                        && (b.style.used_background_color().is_some()
                            || b.style.decor.has_painted_border())
                    {
                        return true;
                    }
                    stack.extend_from_slice(&b.children);
                }
                false
            };
            let pad_or_zero = |v| i64::from(pad_or_zero(v));
            let avail = (i64::from(width)
                - pad_or_zero(style.padding_left)
                - pad_or_zero(style.padding_right))
            .max(0);
            // A nested flex child is a real row item, not a reason to
            // stack: its measured content width is its basis (CSS flex
            // basis auto), a growing child (flex:auto / flex-grow) takes
            // a share of what is left, and a shrinkable child wider than
            // the container shrinks into its share and runs its own row
            // admission at that width. Only an UNSHRINKABLE nested row
            // wider than the container still stacks, because painting it
            // would spill past the border box. Never-painted sub items
            // (whitespace anonymous items, empty wrappers) and out-of-flow
            // sub items (the search icon's absolute svg) take no row
            // space, so they stay out of the measurement.
            let mut refuse_nested = false;
            let mut nested_basis: Vec<(usize, i64)> = Vec::new();
            if row_eligible {
                for &c in kids {
                    if !matches!(self.tree.boxes[c].kind, BoxKind::Flex) {
                        continue;
                    }
                    let sub: Vec<usize> = self.tree.boxes[c].children.clone();
                    let mut sub_total = 0i64;
                    let measurable = true;
                    for &k in &sub {
                        // Whitespace anonymous items are not rendered;
                        // the parent's own border/background does not
                        // make them visible (text boxes carry the
                        // element's computed style here).
                        if ws_text(k) || !visible(k) {
                            continue;
                        }
                        if matches!(
                            self.tree.boxes[k].style.positioned.position,
                            crate::computed_style::Position::Absolute
                                | crate::computed_style::Position::Fixed
                        ) {
                            continue;
                        }
                        let ks = self.tree.boxes[k].style;
                        let nw = if let Some(nw) = self.natural_inline_width(k) {
                            nw
                        } else {
                            let est = self.estimate_text_width(k, 0);
                            // Icon-only kids (hamburger, search): a
                            // small fixed estimate keeps the row.
                            if est == 0 {
                                48
                            } else {
                                est + 8
                            }
                        };
                        sub_total += nw
                            + pad_or_zero(ks.padding_left)
                            + pad_or_zero(ks.padding_right)
                            + self.margin_px(ks.margin_left, width)
                            + self.margin_px(ks.margin_right, width);
                    }
                    nested_basis.push((c, sub_total));
                    // An unshrinkable nested row wider than the container used to stack the whole
                    // row, on the argument that painting it would spill past the border box. Chrome
                    // does spill: the item keeps its content width and the overflow is the page's
                    // problem, not the row's. So the spill is allowed and counted, and only an
                    // unmeasurable child still refuses.
                    if !measurable {
                        refuse_nested = true;
                    } else if sub_total > avail && self.tree.boxes[c].style.flex_shrink == 0 {
                        self.stats.approx("flex-row-overflow-nested-flex");
                    }
                }
            }
            if refuse_nested {
                self.stats.approx("flex-row-refused-nested-flex");
            }
            if row_eligible && !refuse_nested {
                let mut slots: Vec<i64> = Vec::with_capacity(kids.len());
                let mut fixed_total = 0i64;
                let mut flex_count = 0i64;
                for &c in kids {
                    if ws_text(c) {
                        slots.push(i64::MIN);
                        continue;
                    }
                    if !visible(c) {
                        slots.push(i64::MIN);
                        continue;
                    }
                    let cs = self.tree.boxes[c].style;
                    let ml = self.margin_px(cs.margin_left, width);
                    let mr = self.margin_px(cs.margin_right, width);
                    if let Some(w) = self
                        .widths
                        .widths
                        .get(c)
                        .copied()
                        .flatten()
                        .filter(|_| gap == 0 || cs.flex_grow == 0 || cs.width != Length::Auto)
                    {
                        // The width pass reports a CONTENT width; the
                        // slot is border-box sized like the block
                        // path's children and the content-measured
                        // slots below, so a padded item's own row
                        // admission sees its true content width (the
                        // hamburger label keeps 24px, not 8px).
                        let mut v = i64::from(w.content)
                            + pad_or_zero(cs.padding_left)
                            + pad_or_zero(cs.padding_right)
                            + ml
                            + mr;
                        // An UNSHRINKABLE nested row keeps its content width even when the
                        // width pass handed it the container's: that overflow is what Chrome
                        // paints, and the shrink pass below takes the space from the shrinkable
                        // siblings instead.
                        if cs.flex_shrink == 0 {
                            if let Some((_, basis)) = nested_basis.iter().find(|(b, _)| *b == c) {
                                v = v.max(basis + ml + mr);
                            }
                        }
                        slots.push(v);
                        fixed_total += v;
                    } else {
                        // Pure-inline children (nav links etc.):
                        // measure their natural single-line width and
                        // treat it as fixed so equal-share columns do
                        // not wrap single words ("Govern/ance").
                        let nat = if self.deep_pure_inline(&self.tree.boxes[c].children) {
                            self.natural_inline_width(c)
                        } else {
                            None
                        };
                        match nat {
                            Some(nw) if cs.flex_grow == 0 => {
                                // The child keeps its own horizontal
                                // padding inside the slot (blog nav
                                // li.ph4-ns = 32px/side), so the
                                // measured text width must come on
                                // top of it, not instead of it.
                                let v = nw
                                    + pad_or_zero(cs.padding_left)
                                    + pad_or_zero(cs.padding_right)
                                    + ml
                                    + mr;
                                slots.push(v);
                                fixed_total += v;
                                self.stats.approx("flex-row-natural-width");
                            }
                            Some(_) => {
                                // A growing pure-inline child
                                // (flex:1 like mdBook's .menu-title)
                                // takes a share of what is left so
                                // its text-align:center centres
                                // across the row, as flex-basis:0 +
                                // growth does in a real engine.
                                slots.push(-1);
                                flex_count += 1;
                                self.stats.approx("flex-row-inline-grow");
                            }
                            None => {
                                // A nested flex child keeps its
                                // measured content width as a fixed
                                // slot when it does not grow and that
                                // width fits; a growing or too-wide
                                // (but shrinkable) child takes a
                                // share and runs its own admission at
                                // that width below.
                                let basis =
                                    nested_basis.iter().find(|(b, _)| *b == c).map(|(_, n)| *n);
                                match basis {
                                    // An unshrinkable nested item keeps its content width even
                                    // when that overflows: that is what Chrome does, and the
                                    // row's shrink pass below then takes the space from the
                                    // shrinkable siblings.
                                    Some(b)
                                        if cs.flex_grow == 0
                                            && (b <= avail || cs.flex_shrink == 0) =>
                                    {
                                        let v = b + ml + mr;
                                        slots.push(v);
                                        fixed_total += v;
                                        self.stats.approx("flex-row-nested-natural");
                                    }
                                    Some(_) => {
                                        slots.push(-1);
                                        flex_count += 1;
                                        self.stats.approx("flex-row-nested-share");
                                    }
                                    None => {
                                        slots.push(-1);
                                        flex_count += 1;
                                    }
                                }
                            }
                        }
                    }
                }
                if slots.iter().any(|&v| v == i64::MIN) {
                    self.stats.approx("flex-row-empty-child-skipped");
                }
                // Only rendered items participate. Reserve the gutters before
                // distributing free space or shrinking the row.
                let items = slots.iter().filter(|&&v| v != i64::MIN).count();
                let gutters = i64::try_from(items.saturating_sub(1)).unwrap_or(i64::MAX);
                let gap_total = gap.saturating_mul(gutters);
                let avail = (avail - gap_total).max(0);
                let share = if flex_count > 0 {
                    ((avail - fixed_total) / flex_count).max(0)
                } else {
                    0
                };
                // The 64px narrow-column refusal applies only to
                // equal-share columns; content-measured and fixed slots
                // are exempt (a 40px "Talk" tab is fine). A row whose
                // measured widths exceed the container would paint off
                // the right edge, so it refuses too. The refusal guards
                // readable text: a share child with no text at all (the
                // hamburger span, decoration only) paints its background
                // at any width, so it does not trip the guard.
                let share_carries_text = kids.iter().enumerate().any(|(k, &c)| {
                    slots[k] == -1 && {
                        let mut stack = vec![c];
                        let mut found = false;
                        while let Some(n) = stack.pop() {
                            let b = &self.tree.boxes[n];
                            if matches!(b.kind, BoxKind::Text)
                                && b.text.as_deref().is_some_and(|t| !t.trim().is_empty())
                            {
                                found = true;
                                break;
                            }
                            stack.extend_from_slice(&b.children);
                        }
                        found
                    }
                });
                let share_narrow = flex_count > 0 && share < 64 && share_carries_text;
                // Slots lay out starting at the left padding edge, so a
                // row may reach into the container's right padding (which
                // paints nothing) but never past the border box.
                let full = (i64::from(width) - pad_or_zero(style.padding_left) - gap_total).max(0);
                let overflow = fixed_total > full;
                // Measured items slightly wider than the container shrink
                // to fit (CSS Flexbox 1 sec 9.7): each shrinkable fixed
                // slot (flex-shrink > 0, the initial value) gives up space
                // in proportion to its scaled shrink factor (base size x
                // flex-shrink), never below zero. flex-shrink:0 items keep
                // their size; when even shrinking every shrinkable slot to
                // zero cannot fit, the row keeps the overflow fallback
                // below. Only attempted when no child waits on a grow
                // share: negative free space grows nothing.
                let shrunk_slots: Option<Vec<i64>> = if overflow && flex_count == 0 {
                    let weights: Vec<i64> = slots
                        .iter()
                        .enumerate()
                        .map(|(k, &v)| {
                            if v > 0 {
                                v * i64::from(self.tree.boxes[kids[k]].style.flex_shrink)
                            } else {
                                0
                            }
                        })
                        .collect();
                    let weight_sum: i64 = weights.iter().sum();
                    let excess = fixed_total - full;
                    // When the shrinkable slots cannot absorb the whole excess they go to zero and
                    // the rest stays as overflow: the row still lays out and paints past the edge,
                    // which is what Chrome does. Refusing the row here would stack a header that a
                    // browser draws on one line.
                    if weight_sum > 0 {
                        let mut next = slots.clone();
                        let mut order: Vec<usize> =
                            (0..slots.len()).filter(|&k| weights[k] > 0).collect();
                        order.sort_by(|&a, &b| weights[b].cmp(&weights[a]).then(a.cmp(&b)));
                        let mut remaining = excess;
                        for (pos, &k) in order.iter().enumerate() {
                            let cut = if pos + 1 == order.len() {
                                remaining.min(next[k])
                            } else {
                                (excess * weights[k] / weight_sum).min(next[k])
                            };
                            next[k] -= cut;
                            remaining -= cut;
                        }
                        // `remaining` may still be positive when every shrinkable slot is already
                        // at zero; that residue is the overflow the panel paints past its edge.
                        Some(next)
                    } else {
                        None
                    }
                } else {
                    None
                };
                if !share_narrow && (!overflow || shrunk_slots.is_some()) {
                    flex_row = true;
                    if shrunk_slots.is_some() {
                        self.stats.approx("flex-row-shrunk");
                    }
                    flex_slots = Some((shrunk_slots.unwrap_or(slots), share));
                    self.stats.approx("flex-row-basic");
                } else {
                    // Content widths exceed the container, or nothing is
                    // left for an unmeasured child: retry with plain
                    // equal shares (the v1 behavior) so the row stays
                    // horizontal when equal shares still fit text.
                    let visible_count =
                        i64::try_from(slots.iter().filter(|&&v| v != i64::MIN).count())
                            .unwrap_or(i64::MAX);
                    let eq = if visible_count > 0 {
                        avail / visible_count
                    } else {
                        0
                    };
                    if eq >= 64 {
                        flex_row = true;
                        flex_slots = Some((
                            slots
                                .iter()
                                .map(|&v| if v == i64::MIN { i64::MIN } else { -1 })
                                .collect(),
                            eq,
                        ));
                        self.stats.approx("flex-row-equal-fallback");
                        self.stats.approx("flex-row-basic");
                    } else if overflow {
                        // Equal shares would be too narrow to set text in, and stacking a
                        // header on a fixed-width panel is worse than painting past the edge:
                        // keep the measured slots and let the row overflow, counted. Chrome
                        // spills here too.
                        self.stats.approx("flex-row-overflow");
                        flex_row = true;
                        flex_slots = Some((slots.clone(), 0));
                    } else {
                        self.stats.approx("flex-row-refused-narrow");
                        self.stats.approx("flex-as-block");
                    }
                }
            } else {
                self.stats.approx("flex-as-block");
            }
        }
        let (mut content_x, mut top) = (content_x, top);
        let mut out_of_flow = false;
        match style.positioned.position {
            crate::computed_style::Position::Static => {}
            crate::computed_style::Position::Relative | crate::computed_style::Position::Sticky => {
                // Relative (and sticky at scroll offset 0) occupies its static
                // flow space and paints shifted by the resolved offsets.
                let t = self.margin_px_el(index, style.positioned.offsets[0], width);
                let r = self.margin_px_el(index, style.positioned.offsets[1], width);
                let b = self.margin_px_el(index, style.positioned.offsets[2], width);
                let l = self.margin_px_el(index, style.positioned.offsets[3], width);
                let dx = if style.positioned.offsets[3] == Margin::Auto {
                    -r
                } else {
                    l
                };
                let vertical = |offset: Margin, fallback: i64| {
                    if let Margin::Percent(p) = offset {
                        let basis = parent_height
                            .or_else(|| {
                                if node.parent.is_none() {
                                    self.viewport_h
                                } else {
                                    None
                                }
                            })
                            .or_else(|| {
                                node.parent
                                    .and_then(|id| match self.tree.boxes[id].style.height {
                                        Length::Px(n) => Some(n),
                                        _ => None,
                                    })
                            })
                            .unwrap_or(0);
                        i64::from(basis) * i64::from(p) / 10000
                    } else {
                        fallback
                    }
                };
                let dy = if style.positioned.offsets[0] == Margin::Auto {
                    -vertical(style.positioned.offsets[2], b)
                } else {
                    vertical(style.positioned.offsets[0], t)
                };
                if dx != 0 || dy != 0 {
                    self.stats.approx("relative-offset-applied");
                } else {
                    self.stats.approx("relative-as-static");
                }
                content_x += dx;
                top += dy;
            }
            crate::computed_style::Position::Absolute | crate::computed_style::Position::Fixed => {
                // BASIC lane: paint positioned boxes instead of skipping.
                // They take no flow space (the caller adds the returned
                // height, which is forced to zero below). Absolute boxes
                // resolve offsets against the nearest positioned
                // ancestor's origin (threaded as abs_origin); fixed boxes
                // resolve against the page top at scroll 0
                // (fixed-as-absolute). A pair of auto insets keeps the
                // hypothetical static position on that axis.
                // Horizontal inset percentages use the containing block,
                // never the positioned element's own width.
                let mut basis = u32::try_from(self.viewport_w).unwrap_or(width);
                let mut parent = node.parent;
                while let Some(id) = parent {
                    let ancestor = &self.tree.boxes[id];
                    if ancestor.style.positioned.position != crate::computed_style::Position::Static
                        || ancestor.style.page.contain_paint
                    {
                        basis = match ancestor.style.width {
                            Length::Px(w) => w,
                            _ => self
                                .widths
                                .widths
                                .get(id)
                                .copied()
                                .flatten()
                                .map_or(basis, |v| v.content),
                        };
                        break;
                    }
                    parent = ancestor.parent;
                }
                let t = self.margin_px_el(index, style.positioned.offsets[0], width);
                let r = self.margin_px_el(index, style.positioned.offsets[1], basis);
                let b = self.margin_px_el(index, style.positioned.offsets[2], width);
                let l = self.margin_px_el(index, style.positioned.offsets[3], basis);
                if matches!(
                    style.positioned.position,
                    crate::computed_style::Position::Fixed
                ) {
                    self.stats.approx("fixed-as-absolute");
                    let [upper, right, lower, left] = style.positioned.offsets;
                    if left != Margin::Auto || right != Margin::Auto {
                        content_x = if left == Margin::Auto {
                            self.viewport_w - i64::from(width) - r
                        } else {
                            l
                        };
                    }
                    if upper != Margin::Auto || lower != Margin::Auto {
                        top = t - b;
                    }
                } else {
                    let [upper, right, lower, left] = style.positioned.offsets;
                    if left != Margin::Auto || right != Margin::Auto {
                        content_x = abs_origin.0
                            + if left == Margin::Auto {
                                -r - self.margin_px_el(index, style.margin_right, basis)
                            } else {
                                l + self.margin_px_el(index, style.margin_left, basis)
                            };
                    }
                    if upper != Margin::Auto || lower != Margin::Auto {
                        top = abs_origin.1 + if upper == Margin::Auto { -b } else { t };
                    }
                }
                self.stats.approx("positioned-basic");
                out_of_flow = true;
                if hidden {
                    return 0;
                }
            }
        }
        let pad = |v: u32, stats: &mut PartialStats| -> i64 {
            if v == crate::computed_style::PADDING_UNREPRESENTABLE {
                stats.approx("padding-unrepresentable-zeroed");
                0
            } else {
                i64::from(v)
            }
        };
        let pad_top = pad(style.padding_top, &mut self.stats);
        let pad_bot = pad(style.padding_bottom, &mut self.stats);
        let pad_left = pad(style.padding_left, &mut self.stats);
        let pad_right = pad(style.padding_right, &mut self.stats);
        // The first in-flow legend straddles the fieldset border. Its top
        // margin does not push the border down, and its bottom margin still
        // separates it from following content.
        let legend = style
            .page
            .fieldset
            .then(|| {
                node.children.iter().copied().find(|&i| {
                    let s = self.tree.boxes[i].style;
                    s.page.legend
                        && matches!(
                            s.positioned.position,
                            crate::computed_style::Position::Static
                                | crate::computed_style::Position::Relative
                        )
                        && s.positioned.float == crate::computed_style::Float::None
                })
            })
            .flatten();
        let mut legend_gap = None;
        let content_top = top + pad_top;
        // Origin this box hands to absolutely-positioned descendants:
        // itself when positioned, else the inherited one.
        let child_abs_origin = if !style.page.contain_paint
            && matches!(
                style.positioned.position,
                crate::computed_style::Position::Static
            ) {
            abs_origin
        } else {
            let [bt, _, _, bl] = style.decor.used_border();
            (content_x + i64::from(bl), top + i64::from(bt))
        };
        let node = &self.tree.boxes[index];
        let pure_inline = self.deep_pure_inline(&node.children);
        let inner_width = u32::try_from(i64::from(width) - pad_left - pad_right).unwrap_or(0);
        let multicol = style.page.column_count != 0 || style.page.column_width != 0;
        let col_gap = if let Length::Px(g) = style.column_gap {
            g.min(inner_width)
        } else {
            style.font_size
        };
        let columns = if style.page.column_width > 0 {
            (inner_width.saturating_add(col_gap)
                / u32::from(style.page.column_width)
                    .saturating_add(col_gap)
                    .max(1))
            .clamp(1, 64)
        } else {
            u32::from(style.page.column_count.max(1))
        };
        let column_width = if multicol {
            inner_width.saturating_sub((columns - 1).saturating_mul(col_gap)) / columns
        } else {
            inner_width
        };
        let mut content_height: i64 = 0;
        let mut column_overlays = Vec::new();
        if let Some(plan) = plan {
            content_height = (plan.height - pad_top - pad_bot).max(0);
            if matches!(
                style.display,
                crate::computed_style::Display::Grid | crate::computed_style::Display::InlineGrid
            ) {
                let lines = effects::grid_rules(&plan, &style, (content_x, top), node.source);
                self.stats.fills += lines.len();
                list.extend(lines);
            }
            let mut baselines = Vec::new();
            for (child, x, y, w, h) in plan.items {
                let start = list.len();
                if self.tree.boxes[child].kind == BoxKind::Text {
                    if let Err(reason) =
                        self.paint_text_block(index, &[child], content_x + x, top + y, w, list)
                    {
                        self.stats.skip(reason);
                    }
                } else {
                    self.flex_stretch_bg = Some(h);
                    self.containing_height = if let Length::Px(h) = style.height {
                        Some(h)
                    } else {
                        None
                    };
                    self.layout_block(child, content_x + x, top + y, w, list, child_abs_origin);
                    self.flex_stretch_bg = None;
                }
                if style.page.last_baseline
                    && style.page.flex_wrap == crate::computed_style::Wrap::NoWrap
                    && self.tree.boxes[child].style.page.align_self.is_none()
                {
                    let baseline = list[start..].iter().rev().find_map(|cmd| match cmd {
                        Command::GlyphRun { bounds, .. } => {
                            Some(i64::from(bounds.y) + i64::from(bounds.height))
                        }
                        _ => None,
                    });
                    if let Some(b) = baseline {
                        baselines.push((start..list.len(), b));
                    }
                }
            }
            // Approximate the final baseline by the last glyph's ink bottom,
            // including wrapped descendants. Move the entire item together.
            if let Some(target) = baselines.iter().map(|(_, b)| *b).max() {
                for (range, b) in baselines {
                    if table::move_commands(&mut list[range], 0, target - b).is_err() {
                        self.stats.output_truncated = true;
                    }
                }
            }
        } else if pure_inline || (node_kind == BoxKind::ListItem && node.children.is_empty()) {
            let tree = self.tree;
            match self.paint_text_block(
                index,
                &tree.boxes[index].children,
                content_x + pad_left,
                content_top,
                column_width,
                list,
            ) {
                Ok(h) => content_height = h,
                Err(reason) => self.stats.skip(reason),
            }
        } else if flex_row {
            let (slots, share) = flex_slots.take().unwrap();
            let kids = &self.tree.boxes[index].children;
            let align = style.align_items;
            // Cross-axis alignment needs the row height before painting:
            // stretch (the initial value) grows an auto-height item to
            // the line's cross size, center shifts an item down by half
            // the slack. Measure into the real list, roll back, then
            // paint for keeps (the same snapshot pattern the table
            // fallback above uses); the measured heights drive both
            // adjustments below. The line's cross size is the larger of
            // the tallest measured item and this container's own
            // stretched content height, so a stretched container (the
            // hamburger label) centres its children across the stretched
            // height, not the tallest child's.
            let own_floor = flex_stretch_bg
                .filter(|_| !matches!(style.height, Length::Px(_)))
                .map_or(0, |t| t - pad_top - pad_bot);
            let mut measured: Vec<Option<i64>> = vec![None; kids.len()];
            let mut measured_row_h = 0i64;
            // Measurement cost is bounded three ways: a (box, width)
            // pair is measured at most once per page (cache), every
            // measurement visit counts against the global MAX_VISITS
            // budget (only paint output and stats roll back, visits do
            // not), and rows nested deeper than MAX_FLEX_MEASURE_DEPTH
            // skip measurement entirely (counted), painting top-aligned
            // without stretch or centring.
            if self.flex_measure_depth < MAX_FLEX_MEASURE_DEPTH {
                self.flex_measure_depth += 1;
                let mut x = content_x + pad_left;
                for (k, &c) in kids
                    .iter()
                    .enumerate()
                    .filter(|(k, _)| slots[*k] != i64::MIN)
                {
                    let cs = self.tree.boxes[c].style;
                    let ml = self.margin_px(cs.margin_left, width);
                    let mr = self.margin_px(cs.margin_right, width);
                    let slot = if slots[k] >= 0 { slots[k] } else { share };
                    let cw = u32::try_from((slot - ml - mr).max(0)).unwrap_or(u32::MAX);
                    x += ml;
                    let h = if let Some(&h) = self.measure_cache.get(&(c, cw)) {
                        h
                    } else {
                        let entry = list.len();
                        let before = self.stats.clone();
                        let h = self.layout_block(c, x, content_top, cw, list, child_abs_origin);
                        list.truncate(entry);
                        self.stats = before;
                        self.measure_cache.insert((c, cw), h);
                        h
                    };
                    measured[k] = Some(h);
                    measured_row_h = measured_row_h.max(h);
                    x += i64::from(cw) + mr + gap;
                }
                self.flex_measure_depth -= 1;
            } else {
                self.measure_depth_skips.insert(index);
            }
            let cross = measured_row_h.max(own_floor);
            let mut x = content_x + pad_left;
            let mut row_h = 0i64;
            for (k, &c) in kids
                .iter()
                .enumerate()
                .filter(|(k, _)| slots[*k] != i64::MIN)
            {
                let cs = self.tree.boxes[c].style;
                let ml = self.margin_px(cs.margin_left, width);
                let mr = self.margin_px(cs.margin_right, width);
                let slot = if slots[k] >= 0 { slots[k] } else { share };
                let cw = u32::try_from((slot - ml - mr).max(0)).unwrap_or(u32::MAX);
                x += ml;
                let mut item_top = content_top;
                if let (true, Some(h0)) = (
                    matches!(align, crate::computed_style::AlignItems::Center),
                    measured[k],
                ) {
                    let dy = ((cross - h0) / 2).max(0);
                    if dy > 0 {
                        self.stats.approx("flex-row-item-centered");
                        item_top += dy;
                    }
                }
                // The stretch hint is consumed by the item itself below
                // (layout height, then background); it never leaks to
                // descendants. Vertical margins are ignored, disclosed
                // approximation.
                if matches!(align, crate::computed_style::AlignItems::Stretch)
                    && measured[k].is_some()
                    && !matches!(cs.height, Length::Px(_))
                {
                    self.flex_stretch_bg = Some(cross);
                }
                let h = self.layout_block(c, x, item_top, cw, list, child_abs_origin);
                self.flex_stretch_bg = None;
                row_h = row_h.max(h);
                x += i64::from(cw) + mr + gap;
            }
            content_height = row_h;
        } else {
            let mut cursor = content_top;
            // Keep layout in source order. Only positioned siblings that
            // request a nonzero stack level need separate paint storage.
            let layer_start = list.len();
            let mut layers: Vec<(i32, Vec<Command>)> = Vec::new();
            let mut prev_mb = 0i64;
            let mut remainder = 0i64;
            let adjoining = self.adjoining_first(index);
            let child_width = column_width;
            let mut anon: Vec<usize> = Vec::new();
            macro_rules! flush_anon {
                ($cursor:ident) => {
                    if !anon.is_empty() {
                        match self.paint_text_block(
                            index,
                            &anon,
                            content_x + pad_left,
                            $cursor,
                            child_width,
                            list,
                        ) {
                            Ok(h) => $cursor += h,
                            Err(reason) => self.stats.skip(reason),
                        }
                        anon.clear();
                    }
                };
            }
            let children = &self.tree.boxes[index].children;
            // The rendered legend is laid out before all other fieldset
            // children. Keep source order intact for numbering and selectors.
            let mut reordered;
            let siblings = if let Some(pos) = legend
                .and_then(|id| children.iter().position(|&c| c == id))
                .filter(|&pos| pos != 0)
            {
                reordered = children.clone();
                reordered[..=pos].rotate_right(1);
                &reordered
            } else {
                children
            };
            let table_flow = siblings
                .iter()
                .any(|&k| self.tree.boxes[k].kind == BoxKind::Table);
            let mut skip = None;
            let (mut inline_width, mut line_height, mut spaced) = (0_u32, 0_i64, false);
            for (n, &child) in siblings.iter().enumerate() {
                if skip == Some(n) {
                    continue;
                }
                let ckind = self.tree.boxes[child].kind;
                if ckind == BoxKind::AnonymousBlock
                    && self.tree.boxes[child].children.iter().all(|&id| {
                        let b = &self.tree.boxes[id];
                        b.kind == BoxKind::Text
                            && b.text
                                .as_deref()
                                .is_some_and(|s| s.bytes().all(|c| c.is_ascii_whitespace()))
                    })
                {
                    spaced = inline_width > 0;
                    continue;
                }
                let cs = self.tree.boxes[child].style;
                // A measured fraction is atomic but shares a line with
                // surrounding text. Keep both neighbouring runs intact.
                if cs.page.inline_math
                    || (ckind == BoxKind::AnonymousBlock
                        && (siblings
                            .get(n + 1)
                            .is_some_and(|&i| self.tree.boxes[i].style.page.inline_math)
                            || (n > 0 && self.tree.boxes[siblings[n - 1]].style.page.inline_math)))
                {
                    let w = if let (true, Length::Px(w)) = (cs.page.inline_math, cs.width) {
                        w
                    } else {
                        // Source indentation around MathML is collapsible
                        // space, not a row of independently advancing glyphs.
                        let mut advance = 0_u32;
                        let mut pending = inline_width != 0;
                        if let Ok((runs, _)) =
                            self.collect_runs_of(&self.tree.boxes[child].children, cs.color)
                        {
                            for (text, bold, _, size, italic, ..) in runs {
                                let size = if size == 0 { style.font_size } else { size };
                                let face = self.face_for(child);
                                for ch in text.chars() {
                                    if ch.is_ascii_whitespace() {
                                        pending = advance != 0 || inline_width != 0;
                                        continue;
                                    }
                                    if pending {
                                        advance = advance.saturating_add(
                                            face.page_advance(' ', size, bold, italic)
                                                .unwrap_or(size / 4),
                                        );
                                        pending = false;
                                    }
                                    advance = advance.saturating_add(
                                        face.page_advance(ch, size, bold, italic)
                                            .unwrap_or(size / 2),
                                    );
                                }
                            }
                        }
                        advance.saturating_add(style.font_size / 3).max(1)
                    };
                    if w > 0 && w <= child_width {
                        flush_anon!(cursor);
                        cursor += prev_mb;
                        prev_mb = 0;
                        if inline_width.saturating_add(w) > child_width {
                            cursor += line_height;
                            line_height = 0;
                            inline_width = 0;
                        }
                        let pos = content_x + pad_left + i64::from(inline_width);
                        let h = self.layout_block(child, pos, cursor, w, list, child_abs_origin);
                        line_height = line_height.max(h);
                        inline_width += w;
                        spaced = false;
                        continue;
                    }
                }
                // An inline control after a short anonymous text run shares
                // its last line. Reserve the intrinsic text width and margins
                // before laying the two boxes out so neither covers the other.
                if n + 1 < siblings.len()
                    && inline_width == 0
                    && anon.is_empty()
                    && ((ckind == BoxKind::Text
                        && self.tree.boxes[child]
                            .text
                            .as_ref()
                            .is_some_and(|s| !s.trim().is_empty()))
                        || (ckind == BoxKind::AnonymousBlock
                            && self.deep_pure_inline(&self.tree.boxes[child].children)))
                {
                    let next = siblings[n + 1];
                    let ns = self.tree.boxes[next].style;
                    if matches!(
                        ns.display,
                        crate::computed_style::Display::InlineBlock
                            | crate::computed_style::Display::InlineFlex
                    ) && ns.width == Length::Auto
                        && ns.positioned.position == crate::computed_style::Position::Static
                        && ns.positioned.float == crate::computed_style::Float::None
                        && self.deep_pure_inline(&self.tree.boxes[next].children)
                    {
                        let text = self.estimate_text_width(child, style.font_size);
                        let lines = self.tree.boxes[next]
                            .children
                            .split(|&i| self.tree.boxes[i].text.as_deref() == Some("\u{2028}"));
                        let inline = lines
                            .map(|line| {
                                line.iter()
                                    .map(|&id| self.estimate_text_width(id, ns.font_size))
                                    .sum::<i64>()
                            })
                            .max()
                            .unwrap_or_default()
                            + i64::from(pad_or_zero(ns.padding_left))
                            + i64::from(pad_or_zero(ns.padding_right));
                        let ml = self.margin_px(ns.margin_left, child_width);
                        let mr = self.margin_px(ns.margin_right, child_width);
                        let mt = self.margin_px(ns.margin_top, child_width);
                        let mb = self.margin_px(ns.margin_bottom, child_width);
                        if text > 0
                            && inline > 0
                            && ml.min(mr).min(mt).min(mb) >= 0
                            && text + inline + ml + mr <= i64::from(child_width)
                        {
                            let origin = content_x + pad_left;
                            let y = cursor + prev_mb;
                            let h = self.layout_block(
                                next,
                                origin + text + ml,
                                y + mt,
                                u32::try_from(inline).unwrap_or(child_width),
                                list,
                                child_abs_origin,
                            );
                            let line = i64::from(
                                style
                                    .used_line_height(style.font_size + 4)
                                    .unwrap_or(style.font_size + 4),
                            );
                            let offset =
                                (h - i64::from(pad_or_zero(ns.padding_bottom)) - line).max(0);
                            let tw = u32::try_from(text).unwrap_or(child_width);
                            let th = if ckind == BoxKind::Text {
                                self.paint_text_block(
                                    index,
                                    &[child],
                                    origin,
                                    y + mt + offset,
                                    tw,
                                    list,
                                )
                                .unwrap_or_else(|reason| {
                                    self.stats.skip(reason);
                                    0
                                })
                            } else {
                                self.layout_block(
                                    child,
                                    origin,
                                    y + mt + offset,
                                    tw,
                                    list,
                                    child_abs_origin,
                                )
                            };
                            skip = Some(n + 1);
                            cursor = y + mt + (h + mb).max(offset + th);
                            prev_mb = 0;
                            continue;
                        }
                    }
                }
                let row_float = cs.positioned.float == crate::computed_style::Float::Left
                    && cs.positioned.clear == crate::computed_style::Clear::None
                    && matches!(cs.width, Length::Px(_))
                    && matches!(cs.height, Length::Px(_))
                    && (inline_width != 0
                        || siblings.get(n + 1).is_some_and(|&k| {
                            self.tree.boxes[k].style.positioned.float
                                == crate::computed_style::Float::Left
                        }));
                let atomic = row_float
                    || ckind == BoxKind::Flex
                        && matches!(
                            cs.display,
                            crate::computed_style::Display::InlineGrid
                                | crate::computed_style::Display::InlineFlex
                        )
                        && matches!(cs.width, Length::Px(_));
                if (atomic
                    || (ckind == BoxKind::Table
                        && cs.display == crate::computed_style::Display::InlineTable))
                    && cs.positioned.position == crate::computed_style::Position::Static
                    && (row_float || cs.positioned.float == crate::computed_style::Float::None)
                    && [
                        cs.margin_top,
                        cs.margin_bottom,
                        cs.margin_left,
                        cs.margin_right,
                    ]
                    .iter()
                    .all(|v| *v == Margin::Px(0))
                {
                    flush_anon!(cursor);
                    cursor += prev_mb;
                    prev_mb = 0;
                    let gap = if spaced {
                        self.face_for(index)
                            .page_advance(' ', style.font_size, false, false)
                            .unwrap_or(4)
                    } else {
                        0
                    };
                    let dx = inline_width.saturating_add(gap);
                    let start = list.len();
                    self.table_outer_width = 0;
                    let available = if atomic {
                        self.block_child_hgeom(child, child_width).1
                    } else {
                        child_width
                    };
                    let h = self.layout_block(
                        child,
                        content_x + pad_left + i64::from(dx),
                        cursor,
                        available,
                        list,
                        child_abs_origin,
                    );
                    let w = if atomic {
                        available
                    } else {
                        self.table_outer_width
                    };
                    // Wrap an atomic inline as a unit, reusing its paint
                    // commands instead of measuring a second grid.
                    if dx > 0 && dx.saturating_add(w) > child_width {
                        if table::move_commands(&mut list[start..], -i64::from(dx), line_height)
                            .is_err()
                        {
                            self.stats.output_truncated = true;
                            list.truncate(start);
                            break;
                        }
                        cursor += line_height;
                        inline_width = w;
                        line_height = h;
                    } else {
                        inline_width = dx.saturating_add(w);
                        line_height = line_height.max(h);
                    }
                    spaced = false;
                    continue;
                }
                // A break terminates an existing atomic inline row. Painting
                // it again as a text run would introduce an extra empty line.
                let end_line = line_height > 0
                    && ckind == BoxKind::AnonymousBlock
                    && self.tree.boxes[child]
                        .children
                        .iter()
                        .filter_map(|&i| self.tree.boxes[i].text.as_deref())
                        .filter(|t| !t.chars().all(|c| c.is_ascii_whitespace()))
                        .eq(["\u{2028}"])
                    && self.tree.boxes[child]
                        .children
                        .iter()
                        .all(|&i| self.tree.boxes[i].text.is_some());
                cursor += line_height;
                inline_width = 0;
                line_height = 0;
                spaced = false;
                if end_line {
                    continue;
                }
                // Inline runs between block children form an anonymous
                // block (CSS 2.2 9.2.1.1); inline boxes with only inline
                // content join the run, text is always run content.
                if matches!(ckind, BoxKind::Text)
                    || (matches!(ckind, BoxKind::Inline)
                        && self.deep_pure_inline(&self.tree.boxes[child].children))
                {
                    anon.push(child);
                    continue;
                }
                flush_anon!(cursor);
                if let Some(&next) = siblings.get(n + 1) {
                    // A float excludes the following line's inline content, but
                    // the block background still spans the containing block.
                    if cs.positioned.float == crate::computed_style::Float::Left
                        && self.tree.boxes[next].kind == BoxKind::ListItem
                        && self.tree.boxes[next].children.is_empty()
                    {
                        if let Length::Px(w) = cs.width {
                            if w < child_width {
                                cursor += prev_mb;
                                prev_mb = 0;
                                let origin = content_x + pad_left;
                                let start = list.len();
                                let th = self.layout_block(
                                    next,
                                    origin,
                                    cursor,
                                    child_width,
                                    list,
                                    child_abs_origin,
                                );
                                for cmd in &mut list[start..] {
                                    if matches!(cmd, Command::GlyphRun { .. }) {
                                        let _ = table::move_commands(
                                            std::slice::from_mut(cmd),
                                            i64::from(w),
                                            0,
                                        );
                                    }
                                }
                                let fh = self.layout_block(
                                    child,
                                    origin,
                                    cursor,
                                    w,
                                    list,
                                    child_abs_origin,
                                );
                                skip = Some(n + 1);
                                cursor += fh.max(th);
                                continue;
                            }
                        }
                    }
                    if let Some((float, run, w, left)) = self.float_pair(child, next, child_width) {
                        // A float after inline content may still fit alongside
                        // the current line. Measure the two lanes separately
                        // and return to the full width for the next block.
                        cursor += prev_mb;
                        prev_mb = 0;
                        let origin = content_x + pad_left;
                        let fx = if left {
                            origin
                        } else {
                            origin + i64::from(child_width - w)
                        };
                        let tx = if left { origin + i64::from(w) } else { origin };
                        let fh = self.layout_block(float, fx, cursor, w, list, child_abs_origin);
                        let th = self.layout_block(
                            run,
                            tx,
                            cursor,
                            child_width - w,
                            list,
                            child_abs_origin,
                        );
                        cursor += fh.max(th);
                        skip = Some(n + 1);
                        self.stats.approx("float-inline-pair");
                        continue;
                    }
                }
                let cstyle = self.tree.boxes[child].style;
                let containing = width;
                let mt = if legend == Some(child) {
                    let border = i64::from(style.decor.used_border()[0]);
                    let height = match cstyle.height {
                        Length::Px(h) => i64::from(h),
                        _ => border,
                    };
                    top - cursor + (border - height).max(0) / 2
                } else if adjoining == Some(child) {
                    0
                } else if let Margin::Subpixel(units) = cstyle.margin_top {
                    // Round the position after accumulating fractions. Each
                    // row must not introduce another independent pixel error.
                    let units = i64::from(units).max(prev_mb * 64) + remainder;
                    let px = (units + 32).div_euclid(64);
                    remainder = units - px * 64;
                    px
                } else {
                    self.leading_margin(child, containing, prev_mb)
                };
                let mb = self.margin_px(cstyle.margin_bottom, containing);
                let [_, right, _, left] = cstyle.positioned.offsets;
                let decorated = if cstyle.page.intrinsic_width
                    && self.deep_pure_inline(&self.tree.boxes[child].children)
                {
                    self.collect_runs_of(&self.tree.boxes[child].children, cstyle.color)
                        .ok()
                        .and_then(|(runs, _)| {
                            crate::basic_text_paint::decorated_width(
                                &runs,
                                self.face_for(child),
                                &cstyle,
                            )
                        })
                } else {
                    None
                };
                let shrink = cstyle.width == Length::Auto
                    && self.tree.boxes[child].children.iter().any(|&k| {
                        let item = &self.tree.boxes[k];
                        matches!(item.style.width, Length::Px(_))
                            && !matches!(item.style.margin_left, Margin::Percent(_))
                            && !matches!(item.style.margin_right, Margin::Percent(_))
                    })
                    && (ckind == BoxKind::InlineBlock
                        || cstyle.positioned.float != crate::computed_style::Float::None
                        || (matches!(
                            cstyle.positioned.position,
                            crate::computed_style::Position::Absolute
                                | crate::computed_style::Position::Fixed
                        ) && (left == Margin::Auto
                            || right == Margin::Auto
                            || ckind == BoxKind::Table)));
                let inline_text = ckind == BoxKind::InlineBlock
                    && (left == Margin::Auto || right == Margin::Auto)
                    && cstyle.width == Length::Auto
                    && self.deep_pure_inline(&self.tree.boxes[child].children);
                let natural = if inline_text && decorated.is_none() {
                    let w = u32::try_from(self.intrinsic_text_width(child, cstyle.font_size))
                        .unwrap_or(child_width);
                    (w != 0).then_some(w.min(child_width))
                } else if decorated.is_none()
                    && (cstyle.page.max_intrinsic_width
                        || cstyle.page.fit_width
                        || (cstyle.page.intrinsic_width && ckind != BoxKind::Flex)
                        || (shrink && !self.deep_pure_inline(&self.tree.boxes[child].children)))
                {
                    self.intrinsic_edges(child, child_width, 12, &mut 512)
                        .and_then(|(lo, hi)| {
                            if hi == 0 {
                                return None;
                            }
                            let limit = match cstyle.width {
                                Length::Px(n) => n,
                                Length::Percent(n) => {
                                    u32::try_from(u64::from(n) * u64::from(child_width) / 10000)
                                        .ok()?
                                }
                                Length::Auto => child_width,
                            };
                            let limit = if node_kind == BoxKind::Flex
                                && shrink
                                && matches!(
                                    cstyle.positioned.position,
                                    crate::computed_style::Position::Absolute
                                        | crate::computed_style::Position::Fixed
                                ) {
                                node.parent
                                    .and_then(|idx| match self.tree.boxes[idx].style.width {
                                        Length::Px(w) => Some(w),
                                        _ => None,
                                    })
                                    .unwrap_or(limit)
                            } else {
                                limit
                            };
                            Some(limit.clamp(lo, hi.max(lo)))
                        })
                } else {
                    None
                };
                let (ml, cw, _mr) = if cstyle.page.stretch_width {
                    let l = self.margin_px_el(child, cstyle.margin_left, child_width);
                    let r = self.margin_px_el(child, cstyle.margin_right, child_width);
                    let target = match cstyle.width {
                        Length::Px(n) => i64::from(n),
                        Length::Percent(n) => i64::from(n) * i64::from(child_width) / 10000,
                        Length::Auto => i64::from(child_width),
                    };
                    let edges = pad_or_zero(cstyle.padding_left)
                        .saturating_add(pad_or_zero(cstyle.padding_right));
                    (
                        l,
                        u32::try_from((target - l - r).max(i64::from(edges))).unwrap_or(u32::MAX),
                        r,
                    )
                } else if let Some(natural) = decorated.or(natural) {
                    let edges = pad_or_zero(cstyle.padding_left)
                        .saturating_add(pad_or_zero(cstyle.padding_right));
                    (
                        self.margin_px(cstyle.margin_left, width),
                        natural.saturating_add(edges),
                        self.margin_px(cstyle.margin_right, width),
                    )
                } else if cstyle.positioned.position == crate::computed_style::Position::Absolute
                    && cstyle.width == Length::Auto
                    && left != Margin::Auto
                    && right != Margin::Auto
                    && style.positioned.position != crate::computed_style::Position::Static
                {
                    let ml = self.margin_px(cstyle.margin_left, width);
                    let mr = self.margin_px(cstyle.margin_right, width);
                    let [_, br, _, bl] = style.decor.used_border();
                    let space = i64::from(width)
                        - i64::from(bl)
                        - i64::from(br)
                        - self.margin_px(left, width)
                        - self.margin_px(right, width)
                        - ml
                        - mr;
                    (ml, u32::try_from(space.max(0)).unwrap_or(u32::MAX), mr)
                } else if multicol
                    // A column or flex ancestor can narrow this block after
                    // the width pass. Percentages use its actual content box.
                    || self.widths.widths.get(index).copied().flatten()
                        .is_some_and(|w| w.content != child_width)
                    || flex_stretch_bg.is_some()
                    || style.page.intrinsic_width
                    || style.page.fit_width
                    || style.page.stretch_width
                {
                    self.block_child_hgeom(child, child_width)
                } else if self.table_stack_depth > 0 {
                    // The fallback is an intentional block stack. Folded box
                    // edges are already included, and descendants use its
                    // actual inner width rather than the pre-grid width pass.
                    let ml = self.margin_px(cstyle.margin_left, child_width);
                    let mr = self.margin_px(cstyle.margin_right, child_width);
                    let cw = match cstyle.width {
                        Length::Px(value) => value,
                        _ => u32::try_from((i64::from(child_width) - ml - mr).max(0)).unwrap_or(0),
                    };
                    (ml, cw, mr)
                } else if matches!(
                    style.positioned.position,
                    crate::computed_style::Position::Absolute
                        | crate::computed_style::Position::Fixed
                ) {
                    // The prepass cannot see the width resolved from opposing insets.
                    self.block_child_hgeom(child, child_width)
                } else if ckind == BoxKind::Table {
                    match cstyle.width {
                        Length::Px(value) => {
                            (self.margin_px(cstyle.margin_left, child_width), value, 0)
                        }
                        _ => self.block_child_hgeom(child, child_width),
                    }
                } else {
                    match self.widths.widths.get(child).copied().flatten() {
                        Some(w) => {
                            // Engine width pass already resolved geometry;
                            // honor its margins (auto splits included). Its
                            // content width is content-box; the painter wants
                            // the border box.
                            let edge_or_zero = |v: u32| -> u32 {
                                if v == crate::computed_style::PADDING_UNREPRESENTABLE {
                                    0
                                } else {
                                    v
                                }
                            };
                            (
                                w.margin_left,
                                w.content
                                    + edge_or_zero(cstyle.padding_left)
                                    + edge_or_zero(cstyle.padding_right),
                                w.margin_right,
                            )
                        }
                        None => self.block_child_hgeom(child, child_width),
                    }
                };
                // Adjacent vertical margins collapse to the larger one.
                if prev_mb != 0 && mt != 0 {
                    self.stats.approx("margin-collapse-adjacent");
                }
                // Empty in-flow boxes with no vertical edges collapse their
                // margins through to the next sibling.
                let empty = ckind == BoxKind::Block
                    && self.tree.boxes[child].children.is_empty()
                    && cstyle.padding_top == 0
                    && cstyle.padding_bottom == 0
                    && matches!(cstyle.height, Length::Px(0) | Length::Auto)
                    && matches!(cstyle.min_height, Length::Auto | Length::Px(0))
                    && cstyle.positioned.position == crate::computed_style::Position::Static
                    && cstyle.positioned.float == crate::computed_style::Float::None
                    && cstyle.positioned.clear == crate::computed_style::Clear::None
                    && !cstyle.overflow_hidden;
                if empty && mb >= 0 && mt >= 0 {
                    prev_mb = mt.max(mb);
                    continue;
                }
                let positioned = matches!(
                    cstyle.positioned.position,
                    crate::computed_style::Position::Absolute
                        | crate::computed_style::Position::Fixed
                );
                let flow_before = cursor;
                cursor += mt;
                let flex_center = positioned
                    && node_kind == BoxKind::Flex
                    && style.justify_content == crate::computed_style::JustifyContent::Center
                    && left == Margin::Auto
                    && right == Margin::Auto;
                let center_block = content_only
                    && style.text_align == crate::computed_style::TextAlign::Center
                    && cstyle.margin_left == Margin::Px(0)
                    && cstyle.margin_right == Margin::Px(0);
                let child_x = content_x
                    + pad_left
                    + if flex_center {
                        ((i64::from(child_width) - i64::from(cw)) / 2)
                            .max(child_abs_origin.0 - content_x - pad_left)
                    } else if center_block {
                        i64::from((child_width / 2).saturating_sub(cw / 2))
                    } else {
                        ml
                    };
                let mut child_abs_origin = child_abs_origin;
                if positioned
                    && style.positioned.position != crate::computed_style::Position::Static
                {
                    let [upper, right, lower, left] = cstyle.positioned.offsets;
                    if left != Margin::Auto
                        && right != Margin::Auto
                        && cstyle.margin_left == Margin::Auto
                        && cstyle.margin_right == Margin::Auto
                    {
                        let remaining = i64::from(child_width)
                            - i64::from(cw)
                            - self.margin_px(left, child_width)
                            - self.margin_px(right, child_width);
                        child_abs_origin.0 += remaining.max(0) / 2;
                    }
                    if upper != Margin::Auto
                        && lower != Margin::Auto
                        && cstyle.margin_top == Margin::Auto
                        && cstyle.margin_bottom == Margin::Auto
                    {
                        if let (Length::Px(outer), Length::Px(inner)) =
                            (style.height, cstyle.height)
                        {
                            child_abs_origin.1 += (i64::from(outer)
                                - i64::from(inner)
                                - self.margin_px(upper, outer)
                                - self.margin_px(lower, outer))
                            .max(0)
                                / 2;
                        }
                    }
                    if left == Margin::Auto && right != Margin::Auto {
                        child_abs_origin.0 += i64::from(child_width) - i64::from(cw);
                    }
                    if upper == Margin::Auto && lower != Margin::Auto {
                        if let (Length::Px(outer), Length::Px(inner)) =
                            (style.height, cstyle.height)
                        {
                            child_abs_origin.1 += i64::from(outer) - i64::from(inner);
                        }
                    }
                }
                if positioned
                    && cstyle.height == Length::Auto
                    && style.positioned.position != crate::computed_style::Position::Static
                {
                    if let (Length::Px(h), [Margin::Px(t), _, Margin::Px(b), _]) =
                        (style.height, cstyle.positioned.offsets)
                    {
                        self.flex_stretch_bg =
                            Some((i64::from(h) - i64::from(t) - i64::from(b)).max(0));
                    }
                }
                {
                    self.containing_height = match style.height {
                        Length::Px(h) if cstyle.page.column_row => {
                            Some(h.saturating_sub(u32::try_from(cursor - content_top).unwrap_or(0)))
                        }
                        Length::Px(h) => Some(h),
                        _ => flex_stretch_bg.and_then(|v| v.try_into().ok()),
                    };
                }
                let level = cstyle.positioned.z_index;
                let raised_legend = legend == Some(child)
                    && self.tree.boxes[child].children.iter().any(|&id| {
                        matches!(
                            self.tree.boxes[id].style.positioned.position,
                            crate::computed_style::Position::Absolute
                                | crate::computed_style::Position::Fixed
                        )
                    });
                // A scroll container with a definite block size is an
                // atomic fragment. Move its clip and contents together,
                // even when it is taller than an entire column.
                let atomic_column = multicol
                    && !positioned
                    && cstyle.overflow_hidden
                    && matches!(cstyle.height, Length::Px(_));
                let h = if atomic_column
                    || raised_legend
                    || (positioned && (content_only || !table_flow))
                    || (level != 0
                        && cstyle.positioned.position != crate::computed_style::Position::Static)
                {
                    let mut ink = Vec::new();
                    let h =
                        self.layout_block(child, child_x, cursor, cw, &mut ink, child_abs_origin);
                    if atomic_column
                        || (positioned
                            && multicol
                            && level >= 0
                            && cstyle.positioned.offsets == [Margin::Auto; 4])
                    {
                        column_overlays.push((cursor - content_top, ink));
                    } else if !ink.is_empty() {
                        layers.push((level, ink));
                    }
                    h
                } else {
                    self.layout_block(child, child_x, cursor, cw, list, child_abs_origin)
                };
                self.containing_height = None;
                if positioned {
                    cursor = flow_before;
                    continue;
                }
                if legend == Some(child) {
                    // Relative offsets move the legend's paint, not the border gap.
                    legend_gap = Some((child_x, child_x + i64::from(cw)));
                    cursor = (cursor + h).max(content_top);
                } else {
                    cursor += h;
                }
                prev_mb = mb;
            }
            cursor += line_height;
            flush_anon!(cursor);
            if !layers.is_empty() {
                if layers.iter().any(|(level, _)| *level < 0) {
                    layers.insert(0, (0, list.split_off(layer_start)));
                }
                layers.sort_by_key(|(level, _)| *level);
                for (_, ink) in layers {
                    list.extend(ink);
                }
            }
            if !(style.page.intrinsic_height || style.page.intrinsic_width)
                || pad_bot != 0
                || style.overflow_hidden
                || multicol
            {
                cursor += prev_mb;
            }
            content_height = cursor - content_top;
        }
        if multicol && content_height > 0 {
            // A balanced column cannot cut through a protected block or
            // separate a run of neighbours connected by break-after:avoid.
            // Positioned descendants whose containing block fragments
            // here may paint past the in-flow end. Balance the full extent
            // so their ink stays in the available columns before a spanner.
            let mut extent = content_height;
            if style.page.column_row {
                for cmd in &list[entry_len..] {
                    let (Command::Fill { rect, .. } | Command::GlyphRun { bounds: rect, .. }) = cmd
                    else {
                        continue;
                    };
                    extent = extent.max(i64::from(rect.y) + i64::from(rect.height) - content_top);
                }
            }
            let mut balance = (extent + i64::from(columns) - 1) / i64::from(columns);
            let mut group = 0_i64;
            for &child in &node.children {
                let b = &self.tree.boxes[child];
                if b.kind == BoxKind::Text || b.kind == BoxKind::AnonymousBlock {
                    continue;
                }
                let s = b.style;
                if s.height == Length::Auto
                    && self.deep_pure_inline(&b.children)
                    && !matches!(
                        s.positioned.position,
                        crate::computed_style::Position::Absolute
                            | crate::computed_style::Position::Fixed
                    )
                {
                    let line = s
                        .used_line_height(s.font_size + 4)
                        .unwrap_or(s.font_size + 4);
                    balance = balance.max(i64::from(line).min(content_height));
                }
                if s.page.avoid_inside {
                    if let Length::Px(h) = s.height {
                        group += i64::from(h);
                        balance = balance.max(group.min(content_height));
                    }
                } else {
                    group = 0;
                }
                if !s.page.avoid_after {
                    group = 0;
                }
            }
            let limit = match style.height {
                Length::Px(h) if style.page.column_fill_auto => i64::from(h),
                Length::Px(h) => balance.min(i64::from(h)),
                _ if style.page.column_row => {
                    parent_height.map_or(balance, |h| balance.min(i64::from(h).max(1)))
                }
                _ => node
                    .parent
                    .and_then(|id| {
                        let outer = self.tree.boxes[id].style;
                        let Length::Px(h) = outer.height else {
                            return None;
                        };
                        (outer.page.column_count > 1)
                            .then_some((i64::from(h) * i64::from(outer.page.column_count)).max(1))
                    })
                    .map_or(balance, |capacity| balance.min(capacity)),
            };
            let fixed = i64::from(style.page.column_height);
            let limit = if fixed > 0 { fixed } else { limit };
            let outer = node.parent.and_then(|parent| {
                let s = self.tree.boxes[parent].style;
                let Length::Px(h) = s.height else { return None };
                (h > 0 && s.page.column_count > 1)
                    .then_some((i64::from(h), i64::from(h) * i64::from(s.page.column_count)))
            });
            let rows = if fixed > 0 && !style.page.column_no_wrap {
                Some(effects::ColumnRows {
                    columns: i64::from(columns),
                    height: fixed,
                    gap: match style.page.row_gap {
                        Length::Px(gap) => i64::from(gap),
                        _ => 0,
                    },
                    outer,
                })
            } else {
                // Exhaust the inner columns in reading order before moving
                // to the next fragment of the containing multicolumn box.
                outer.and_then(|(height, _)| {
                    (limit > height && fixed == 0).then_some(effects::ColumnRows {
                        columns: i64::from(columns),
                        height,
                        gap: 0,
                        outer: None,
                    })
                })
            };
            let pitch = effects::ColumnPitch {
                span: i64::from(inner_width) + i64::from(col_gap),
                count: i64::from(columns),
            };
            if effects::fragment(list, entry_len, content_top, pitch, limit, rows) {
                if let Some(rule) = style.page.column_rule {
                    let (stroke, color) = rule.resolve(style.color);
                    let rule_height = match style.height {
                        Length::Px(h) => i64::from(h),
                        _ => limit,
                    };
                    let used = ((content_height + limit - 1) / limit).min(i64::from(columns));
                    for n in 1..used {
                        let mid = content_x + pad_left + pitch.offset(n) - i64::from(col_gap) / 2;
                        let x = mid - i64::from(stroke) / 2;
                        if let Some(rect) = effects::Edges(
                            x,
                            content_top,
                            x + i64::from(stroke),
                            content_top + rule_height,
                        )
                        .rect()
                        {
                            list.push(Command::Fill {
                                rect,
                                color: rgb(color),
                                source: Source {
                                    node: node.source,
                                    action: None,
                                    text_range: None,
                                },
                            });
                            self.stats.fills += 1;
                        }
                    }
                }
                // A static position belongs to a column, but the box
                // itself belongs to its outer positioned containing block.
                for (offset, mut ink) in column_overlays.drain(..) {
                    let col = (offset / limit).max(0);
                    let shift = pitch.offset(col);
                    if table::move_commands(&mut ink, shift, -col * limit).is_ok() {
                        list.extend(ink);
                    } else {
                        self.stats.output_truncated = true;
                    }
                }
                content_height = rows.map_or(limit, |r| {
                    let row_size = r.columns * r.height;
                    let start = (content_height - 1) / row_size * row_size;
                    let (_, top, _) = r.slot(start);
                    let height = r.outer.map_or(r.height, |(_, capacity)| {
                        if capacity > top {
                            limit.min(capacity - top)
                        } else {
                            limit
                        }
                    });
                    top.saturating_add(height)
                });
            } else {
                self.stats.approx("fragmentation-limit");
            }
        }
        for (_, ink) in column_overlays {
            list.extend(ink);
        }
        // The painter receives a border-box width. Height declarations use
        // the authored sizing box, with folded padding+border edges once.
        if let (false, Length::Px(h)) = (content_only, style.height) {
            let specified = if style.box_sizing == crate::computed_style::BoxSizing::BorderBox {
                (i64::from(h) - pad_top - pad_bot).max(0)
            } else {
                i64::from(h)
            };
            // Overflowing text may paint beyond its box. It must not
            // expand the background or move following siblings.
            content_height = if style.page.max_intrinsic_height {
                specified.min(content_height)
            } else if legend.is_some() {
                specified.max(content_height)
            } else {
                specified
            };
        }
        // align-items:stretch grows an auto-height flex item's used
        // height to the line's cross size (CSS Flexbox 1 sec 9.4), so
        // the item's own cross-axis alignment and background see the
        // stretched height. Definite px heights keep their size.
        if let Some(target) = flex_stretch_bg {
            if !matches!(style.height, Length::Px(_)) {
                let floor = target - pad_top - pad_bot;
                if floor > content_height {
                    self.stats.approx("flex-row-stretch-height");
                    content_height = floor;
                }
            }
        }
        if !content_only {
            let edges = if style.box_sizing == crate::computed_style::BoxSizing::BorderBox {
                pad_top + pad_bot
            } else {
                0
            };
            if let Length::Px(limit) = style.positioned.max_height {
                content_height = content_height.min((i64::from(limit) - edges).max(0));
            }
            if let Length::Px(limit) = style.min_height {
                content_height = content_height.max((i64::from(limit) - edges).max(0));
            }
        }
        // Background: padding box, inserted behind everything this subtree
        // emitted. The root's background is the canvas fill (already first).
        let edges = effects::Edges(
            content_x,
            top,
            content_x + i64::from(width),
            top + pad_top + content_height + pad_bot,
        );
        if let Some((value, meter)) = style.page.gauge.filter(|_| !content_only) {
            let effects::Edges(x, y, r, b) = edges.padding(&style);
            let inset = (b - y).max(0) / 4;
            let filled = x + (r - x) * i64::from(value) / 1000;
            for (end, shade) in [
                (r, 0xef_ef_ef),
                (filled, if meter { 0x10_7d_18 } else { 0x10_65_cd }),
            ] {
                if let Some(rect) = effects::Edges(x, y + inset, end, b - inset).rect() {
                    list.push(Command::Fill {
                        rect,
                        color: rgb(shade),
                        source: Source {
                            node: node.source,
                            action: None,
                            text_range: None,
                        },
                    });
                    self.stats.fills += 1;
                }
            }
        }
        if !content_only && style.overflow_hidden && list.len() > entry_len {
            if let Some(rect) = edges.padding(&style).rect() {
                list.insert(entry_len, Command::PushClip(rect));
                list.push(Command::PopClip);
            }
        }
        if let Some(shadow) = style.page.page_shadow.filter(|_| !content_only) {
            let area = if shadow.inset {
                edges.padding(&style)
            } else {
                edges
            };
            let ink = area.shadow(shadow, node.source);
            if !shadow.inset {
                bg_insert_at += ink.len();
            }
            self.stats.fills += ink.len();
            list.splice(entry_len..entry_len, ink);
        }
        let mut bg_color_inserted = false;
        if !content_only && Some(index) != self.tree.roots.first().copied() {
            if let Some(color) = style.used_background_color() {
                if let Some(rect) = edges.background(&style).rect() {
                    list.insert(
                        bg_insert_at,
                        Command::Fill {
                            rect,
                            color: rgb(color),
                            source: Source {
                                node: node.source,
                                action: None,
                                text_range: None,
                            },
                        },
                    );
                    self.stats.fills += 1;
                    bg_color_inserted = true;
                }
            }
            // A background image goes directly above that box's colour and
            // below everything the box contains. The bitmap is supplied by the
            // host when it rasterizes; with none supplied this paints nothing.
            if style.decor.image != 0 {
                let bw = i64::from(width);
                let bh = pad_top + content_height + pad_bot;
                if let (true, Ok(x), Ok(y), Ok(w), Ok(h)) = (
                    bw > 0 && bh > 0,
                    i32::try_from(content_x),
                    i32::try_from(top),
                    u32::try_from(bw),
                    u32::try_from(bh),
                ) {
                    list.insert(
                        bg_insert_at + usize::from(bg_color_inserted),
                        Command::BgImage {
                            area: Rect {
                                x,
                                y,
                                width: w,
                                height: h,
                            },
                            spec: style.decor.bg,
                            source: Source {
                                node: self.tree.boxes[index].source,
                                action: None,
                                text_range: None,
                            },
                        },
                    );
                    self.stats.approx("background-image-placed");
                }
            }
        }
        if !content_only && style.paints_outline() {
            let offset = i64::from(style.outline_offset);
            let area = effects::Edges(
                content_x - offset,
                top - offset,
                content_x + i64::from(width) + offset,
                top + pad_top + content_height + pad_bot + offset,
            );
            let outline = crate::computed_style::PageShadow {
                dx: 0,
                dy: 0,
                spread: i32::try_from(style.outline_width).unwrap_or(i32::MAX),
                inset: false,
                rgb: style.outline_color.unwrap_or(style.color),
            };
            let commands = area.shadow(outline, node.source);
            self.stats.fills += commands.len();
            list.extend(commands);
        }
        // Box-tree padding already folds in border widths. Paint each border
        // inside that reserved edge instead of expanding geometry a second time.
        {
            let used = style.decor.used_border();
            if !content_only && used.iter().any(|w| *w > 0) {
                let pb_w = i64::from(width);
                let pb_h = pad_top + content_height + pad_bot;
                let (bt, br, bb, bl) = (used[0], used[1], used[2], used[3]);
                let color_for = |side: usize| -> Option<u32> {
                    match style.decor.border_color[side] {
                        crate::computed_style::BorderColor::Transparent => None,
                        crate::computed_style::BorderColor::CurrentColor => Some(style.color),
                        crate::computed_style::BorderColor::Opaque(v) => Some(v),
                    }
                };
                // Track the extra ink independently of text and background
                // commands. Sibling order must not turn dots into solid edges.
                let mut remaining =
                    crate::display_list::MAX_COMMANDS.saturating_sub(self.border_segments);
                let mut emit = |x: i64, y: i64, w: i64, h: i64, side: usize| {
                    if w <= 0 || h <= 0 {
                        return;
                    }
                    let Some(col) = color_for(side) else { return };
                    if let (Ok(x), Ok(y), Ok(w), Ok(h)) = (
                        i32::try_from(x),
                        i32::try_from(y),
                        u32::try_from(w),
                        u32::try_from(h),
                    ) {
                        // Border sits above its own background, not under it.
                        let insert_at = list.len();
                        list.insert(
                            insert_at,
                            Command::Fill {
                                rect: Rect {
                                    x,
                                    y,
                                    width: w,
                                    height: h,
                                },
                                color: rgb(col),
                                source: Source {
                                    node: self.tree.boxes[index].source,
                                    action: None,
                                    text_range: None,
                                },
                            },
                        );
                        bg_insert_at += 1;
                        self.stats.fills += 1;
                        self.stats.approx("border-side");
                    }
                };
                let (bt, br, bb, bl) = (i64::from(bt), i64::from(br), i64::from(bb), i64::from(bl));
                for (side, (x, y, w, h)) in [
                    (content_x, top, pb_w, bt),
                    (content_x + pb_w - br, top, br, pb_h),
                    (content_x, top + pb_h - bb, pb_w, bb),
                    (content_x, top, bl, pb_h),
                ]
                .into_iter()
                .enumerate()
                {
                    use crate::computed_style::BorderStyle;
                    let border = style.decor.border_style[side];
                    let (length, thickness) = if side % 2 == 0 { (w, h) } else { (h, w) };
                    if thickness == 0 {
                        continue;
                    }
                    if let Some((a, b)) = legend_gap.filter(|_| side == 0) {
                        emit(x, y, a.clamp(x, x + w) - x, h, side);
                        let right = b.clamp(x, x + w);
                        emit(right, y, x + w - right, h, side);
                        continue;
                    }
                    if matches!(border, BorderStyle::Dashed | BorderStyle::Dotted)
                        && length > thickness
                    {
                        let segment = if border == BorderStyle::Dashed {
                            thickness * 3
                        } else {
                            thickness
                        };
                        // Bound the display list even for giant offscreen boxes.
                        let count = (1 + length / (2 * segment)).min(256);
                        let extra = usize::try_from(count - 1).unwrap_or(usize::MAX);
                        if extra > remaining {
                            emit(x, y, w, h, side);
                            continue;
                        }
                        remaining -= extra;
                        self.border_segments += extra;
                        for part in 0..count {
                            let start = part * (length - segment).max(0) / (count - 1).max(1);
                            if side % 2 == 0 {
                                emit(x + start, y, segment.min(w), h, side);
                            } else {
                                emit(x, y + start, w, segment.min(h), side);
                            }
                        }
                    } else if border == BorderStyle::Double && w.min(h) >= 3 {
                        if side % 2 == 0 {
                            let t = (h + 1) / 3;
                            let (outer, inner) = if side == 0 {
                                (y, y + h - t)
                            } else {
                                (y + h - t, y)
                            };
                            emit(x, outer, w, t, side);
                            emit(x + bl * 2 / 3, inner, w - (bl + br) * 2 / 3, t, side);
                        } else {
                            let t = (w + 1) / 3;
                            let (outer, inner) = if side == 3 {
                                (x, x + w - t)
                            } else {
                                (x + w - t, x)
                            };
                            emit(outer, y, t, h, side);
                            emit(inner, y + bt * 2 / 3, t, h - (bt + bb) * 2 / 3, side);
                        }
                    } else {
                        emit(x, y, w, h, side);
                    }
                }
            }
        }
        if style.page.opacity != 255 && !hidden {
            effects::fade(&mut list[entry_len..], style.page.opacity);
        }
        if hidden || style.page.opacity == 0 {
            self.border_segments = segments_before;
            list.truncate(entry_len);
        } else if out_of_flow {
            // Fully off-canvas positioned boxes emit nothing (slide-out
            // panels parked just outside the viewport otherwise smear
            // clipped slivers along the edge).
            let pb_w = i64::from(width);
            let pending_column = node.parent.is_some_and(|i| {
                let flow = self.tree.boxes[i].style.page;
                flow.column_count > 0 || flow.column_width > 0
            });
            if !pending_column && (content_x + pb_w <= 0 || content_x >= self.viewport_w) {
                list.truncate(entry_len);
                self.stats.skip("positioned-offscreen");
            }
        }
        if !content_only {
            self.stats.blocks_painted += 1;
        }
        if out_of_flow {
            return 0;
        }
        let total = content_height + pad_top + pad_bot;
        if total > 100_000 {
            eprintln!("HUGE block index={index} kind={node_kind:?} total={total} content={content_height} pad_t={pad_top} pad_b={pad_bot} height_style={:?}", style.height);
        }
        total
    }
}

/// BASIC intake retains HTML tables for Page-view grid layout. Unsupported
/// grids use the counted stacked fallback; presentational bgcolor and form
/// control rewriting remain intake approximations.
#[expect(clippy::too_many_lines)]
fn normalize_tables_and_presentational(input: &[u8]) -> (Vec<u8>, usize, usize) {
    let mut out = Vec::with_capacity(input.len());
    let table_rows_flexed = 0usize;
    let mut form_chrome = 0usize;
    let mut math_depth = 0u16;
    let mut i = 0usize;
    while i < input.len() {
        if input[i] == b'<' && i + 1 < input.len() && input[i + 1] != b'!' {
            // Find the tag end (quote-aware).
            let mut j = i + 1;
            let mut quote: Option<u8> = None;
            while j < input.len() {
                match (quote, input[j]) {
                    (None, b'"') => quote = Some(b'"'),
                    (None, b'\'') => quote = Some(b'\''),
                    (Some(q), c) if c == q => quote = None,
                    (None, b'>') => break,
                    _ => {}
                }
                j += 1;
            }
            let tag_end = j.min(input.len());
            if tag_end == input.len() {
                out.extend_from_slice(&input[i..]);
                break;
            }
            let tag = &input[i..tag_end];
            // HTML integration points in MathML annotations can contain a
            // complete HTML document. In Page view they are metadata, not
            // siblings of the surrounding paragraph. Keep the original DOM
            // source available for Reader and export.
            let tag_name = tag[1..]
                .split(u8::is_ascii_whitespace)
                .next()
                .unwrap_or_default();
            if tag_name.eq_ignore_ascii_case(b"math") {
                math_depth = math_depth.saturating_add(1);
            }
            if tag_name.eq_ignore_ascii_case(b"/math") {
                math_depth = math_depth.saturating_sub(1);
            }
            if math_depth > 0 && tag_name.eq_ignore_ascii_case(b"annotation-xml") {
                let close = find_close(input, tag_end, b"annotation-xml");
                if close < input.len() {
                    i = skip_close(input, close);
                    continue;
                }
                math_depth = 0;
            }
            // Form controls -> static text approximations (the engine has
            // no form-control boxes; same philosophy as img->alt).
            // <input>: hide private fields and show choice state; submit/button/reset
            // show their value; text-like inputs show value or
            // placeholder. <textarea>: its text content. <select>: the
            // selected (else first) option's text. All escaped.
            if tag.len() >= 6
                && tag[1..6].eq_ignore_ascii_case(b"input")
                && matches!(
                    tag.get(6),
                    None | Some(b' ' | b'\t' | b'\n' | b'\r' | b'/' | b'>')
                )
            {
                let ty = extract_attr(tag, b"type").unwrap_or(b"text");
                let is_button = ty.eq_ignore_ascii_case(b"submit")
                    || ty.eq_ignore_ascii_case(b"button")
                    || ty.eq_ignore_ascii_case(b"reset");
                let emit = if ty.eq_ignore_ascii_case(b"hidden") {
                    None
                } else if ty.eq_ignore_ascii_case(b"checkbox") || ty.eq_ignore_ascii_case(b"radio")
                {
                    let checked = has_html_attribute(tag, b"checked");
                    let marker = match (ty.eq_ignore_ascii_case(b"radio"), checked) {
                        (true, true) => b"(*) ",
                        (true, false) => b"( ) ",
                        (false, true) => b"[x] ",
                        (false, false) => b"[ ] ",
                    };
                    out.extend_from_slice(marker);
                    form_chrome += 1;
                    None
                } else if ty.eq_ignore_ascii_case(b"password") {
                    Some(b"Password".as_slice())
                } else if is_button {
                    Some(extract_attr(tag, b"value").unwrap_or(b"Submit"))
                } else {
                    // Text-like inputs always get a chrome box, even when
                    // empty: an undrawn text field reads as a hole.
                    Some(
                        extract_attr(tag, b"value")
                            .or_else(|| extract_attr(tag, b"placeholder"))
                            .unwrap_or(b""),
                    )
                };
                if let Some(text) = emit {
                    // Basic form chrome: a bordered block box (the class
                    // attribute is preserved so page styling still
                    // applies; the chrome border is only a fallback).
                    out.extend_from_slice(b"<div");
                    if let Some(cls) = extract_attr(tag, b"class") {
                        out.extend_from_slice(b" class=\"");
                        for &byte in cls {
                            if byte == b'"' {
                                out.extend_from_slice(b"&quot;");
                            } else {
                                out.push(byte);
                            }
                        }
                        out.extend_from_slice(b"\"");
                    }
                    if is_button {
                        out.extend_from_slice(
                            b" style=\"border:1px solid #808080;padding:2px 6px;margin:2px 0\">",
                        );
                    } else {
                        out.extend_from_slice(
                            b" style=\"border:1px solid #a6a6a6;padding:3px;margin:2px 0\">",
                        );
                    }
                    push_escaped(&mut out, &decode_attr_entities(text));
                    out.extend_from_slice(b"</div>");
                    form_chrome += 1;
                }
                i = (tag_end + 1).min(input.len());
                continue;
            }
            // Textarea is an HTML raw text element. Preserve the tag and
            // its selector attributes and let the parser decode the contents.
            if tag
                .get(1..9)
                .is_some_and(|s| s.eq_ignore_ascii_case(b"textarea"))
                && matches!(tag.get(9), Some(b' ' | b'\t' | b'\n' | b'\r' | b'/' | b'>'))
            {
                let close = find_close(input, tag_end, b"textarea");
                let end = skip_close(input, close);
                out.extend_from_slice(&input[i..end]);
                form_chrome += 1;
                i = end;
                continue;
            }
            if tag.len() >= 7
                && tag[1..].starts_with(b"select")
                && matches!(
                    tag.get(7),
                    None | Some(b' ' | b'\t' | b'\n' | b'\r' | b'/' | b'>')
                )
            {
                if has_html_attribute(tag, b"multiple")
                    || extract_attr(tag, b"size")
                        .and_then(|s| std::str::from_utf8(s).ok()?.parse::<u32>().ok())
                        .is_some_and(|n| n > 1)
                {
                    out.extend_from_slice(&input[i..=tag_end]);
                    i = tag_end + 1;
                    form_chrome += 1;
                    continue;
                }
                let close = find_close(input, tag_end, b"select");
                let inner = &input[tag_end + 1..close];
                if let Some(text) = selected_option_text(inner) {
                    out.extend_from_slice(&input[i..=tag_end]);
                    out.extend_from_slice(b"<option selected>");
                    push_escaped(&mut out, &text);
                    out.extend_from_slice(b"</option></select>");
                    form_chrome += 1;
                }
                i = skip_close(input, close);
                continue;
            }
            // Tag name span (after optional '/').
            let mut k = i + 1;
            if k < tag_end && input[k] == b'/' {
                k += 1;
            }
            let name_start = k;
            while k < tag_end && input[k].is_ascii_alphabetic() {
                k += 1;
            }
            let name = &input[name_start..k];
            let bounded =
                k >= tag_end || matches!(input[k], b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'/');
            let lower: Vec<u8> = name.iter().map(u8::to_ascii_lowercase).collect();
            // Preserve form, button, fieldset and legend tags for selector
            // matching. Editable values stay in Browse's native controls.
            // Presentational bgcolor -> style="background-color:..." (only
            // #hex and plain color names, and only when the tag has no
            // style attribute already).
            let bg = extract_attr(tag, b"bgcolor").filter(|v| {
                !v.is_empty()
                    && v.iter()
                        .all(|b| b.is_ascii_alphanumeric() || *b == b'#' || *b == b'%')
                    && extract_attr(tag, b"style").is_none()
            });
            // Cell align hints retain the existing inline intake approximation.
            // Table width is supplied at low priority in the Page-table style entry.
            let hint = {
                let cell = matches!(lower.as_slice(), b"td" | b"th");
                let align = extract_attr(tag, b"align").filter(|v| {
                    cell && (v.eq_ignore_ascii_case(b"left")
                        || v.eq_ignore_ascii_case(b"right")
                        || v.eq_ignore_ascii_case(b"center"))
                });
                if bounded && extract_attr(tag, b"style").is_none() && align.is_some() {
                    let mut text = Vec::new();
                    if let Some(a) = align {
                        text.extend_from_slice(b"text-align:");
                        text.extend(a.iter().map(u8::to_ascii_lowercase));
                    }
                    Some(text)
                } else {
                    None
                }
            };
            if bg.is_some() || hint.is_some() {
                out.extend_from_slice(&input[i..name_start]);
                out.extend_from_slice(name);
                out.extend_from_slice(&input[k..tag_end]);
                if bg.is_some() || hint.is_some() {
                    out.extend_from_slice(b" style=\"");
                    if let Some(v) = bg {
                        out.extend_from_slice(b"background-color:");
                        out.extend_from_slice(v);
                        out.push(b';');
                    }
                    if let Some(h) = &hint {
                        out.extend_from_slice(h);
                    }
                    out.extend_from_slice(b"\"");
                }
                i = tag_end;
                continue;
            }
            out.extend_from_slice(tag);
            i = tag_end;
            continue;
        }
        out.push(input[i]);
        i += 1;
    }
    (out, table_rows_flexed, form_chrome)
}

/// Full basic-mode intake normalization: presentational/form rewrite,
/// then the data-sheet rule prefilter. Both are BASIC-mode intake
/// approximations. CSS is NO LONGER byte-folded here: `:link`/`:visited`
/// are handled by the state-aware parse entry (`:link` matches an
/// href-present hyperlink under the caller's `FreshNoHistory` guarantee,
/// `:visited` never matches), and `pt` lengths are parsed by the length
/// parser (1pt = 4/3px in the existing fixed-point contract).
#[must_use]
pub fn normalize_for_basic(input: &[u8], viewport_width_px: u32) -> Vec<u8> {
    normalize_for_basic_stats(input, viewport_width_px).0
}

/// [`normalize_for_basic`] with the prefilter counts exposed for the
/// harness census line.
#[must_use]
pub fn normalize_for_basic_stats(
    input: &[u8],
    viewport_width_px: u32,
) -> (Vec<u8>, PrefilterStats) {
    normalize_for_basic_full(input, viewport_width_px).0
}

/// Full intake: normalized html, prefilter counts, the reserved legacy
/// table-row counter (now zero), and the form-chrome rewrite counter. Image payloads travel with the box tree
/// now (`BoxTree::images_in_order`); the harness pairs them with the
/// sentinel rectangles in the raster.
#[must_use]
pub fn normalize_for_basic_full(
    input: &[u8],
    viewport_width_px: u32,
) -> ((Vec<u8>, PrefilterStats), usize, usize) {
    let (out, table_rows_flexed, form_chrome) = normalize_tables_and_presentational(input);
    let (filtered, pf) = prefilter_data_sheets_for_basic(&out, viewport_width_px);
    ((filtered, pf), table_rows_flexed, form_chrome)
}

/// Sentinel background colour for image marker div number `idx`
/// (document order). rgb(1, hi, lo) is astronomically unlikely as author
/// content and survives the engine's integer colour path.
#[must_use]
pub fn image_sentinel(idx: usize) -> (u8, u8, u8) {
    let bytes = idx.to_le_bytes();
    (1, bytes[1], bytes[0])
}

/// Counts from [`prefilter_data_sheets_for_basic`].
#[derive(Clone, Copy, Debug, Default)]
pub struct PrefilterStats {
    pub sheets_touched: usize,
    pub rules_kept: usize,
    pub rules_dropped: usize,
    /// Positioned rules carrying a fully off-canvas transform (e.g.
    /// `transform: translateX(calc(-100% - 10px))` on a fixed drawer):
    /// the engine has no transform support, so the element would paint
    /// on top of the page. Folded to display:none, matching the
    /// JS-unrevealed static state.
    pub offcanvas_static: usize,
    /// Rules matching the classic screen-reader-only pattern
    /// (position:absolute, 1px box, overflow:hidden). The engine does
    /// not clip overflow, so the text paints as a sliver column; folded
    /// to display:none, which matches the sighted rendering.
    pub visually_hidden_folded: usize,
    /// @media blocks whose width conditions evaluate false at the
    /// basic viewport width and were dropped whole. Unconditionally
    /// applying them was the source of mobile-chrome-over-desktop
    /// overlap defects.
    pub media_blocks_dropped: usize,
}

/// Document key census for the prefilter: tag names (lowercased), class
/// tokens and ids exactly as written. The scan only ever ADDS keys
/// (script/style text included), so a census error biases toward keeping
/// a rule, never toward a wrong drop.
struct Census {
    tags: BTreeSet<Vec<u8>>,
    classes: BTreeSet<Vec<u8>>,
    ids: BTreeSet<Vec<u8>>,
}

#[expect(clippy::many_single_char_names)]
fn census_of(html: &[u8]) -> Census {
    let mut c = Census {
        tags: BTreeSet::new(),
        classes: BTreeSet::new(),
        ids: BTreeSet::new(),
    };
    let mut i = 0usize;
    while i < html.len() {
        if html[i] == b'<' && i + 1 < html.len() {
            if html[i + 1..].starts_with(b"!--") {
                // comment: skip to -->
                let mut j = i + 4;
                while j + 2 < html.len() && !html[j..].starts_with(b"-->") {
                    j += 1;
                }
                i = (j + 3).min(html.len());
                continue;
            }
            if html[i + 1].is_ascii_alphabetic() {
                let mut j = i + 1;
                while j < html.len() && html[j].is_ascii_alphanumeric() {
                    j += 1;
                }
                let tag: Vec<u8> = html[i + 1..j].iter().map(u8::to_ascii_lowercase).collect();
                if !tag.is_empty() {
                    c.tags.insert(tag);
                }
                // attributes until '>' quote-aware
                let mut k = j;
                let mut quote: Option<u8> = None;
                while k < html.len() {
                    match (quote, html[k]) {
                        (None, b'"') => quote = Some(b'"'),
                        (None, b'\'') => quote = Some(b'\''),
                        (Some(q), ch) if ch == q => quote = None,
                        (None, b'>') => break,
                        _ => {}
                    }
                    k += 1;
                }
                let span = &html[j..k.min(html.len())];
                collect_attr_tokens(span, b"class", &mut c.classes);
                collect_attr_tokens(span, b"id", &mut c.ids);
                i = k;
            }
        }
        i += 1;
    }
    c
}

/// Collect attribute values (class splits on whitespace, id whole). Attribute names match case-insensitively,
/// whitespace is allowed around `=`, and quoted and unquoted values both count: missing a key here would let the
/// prefilter drop a rule that does match, so every form HTML allows is read.
#[expect(clippy::many_single_char_names)]
fn collect_attr_tokens(span: &[u8], attr: &[u8], set: &mut BTreeSet<Vec<u8>>) {
    let n = attr.len();
    let mut i = 0usize;
    while i + n < span.len() {
        let boundary = i == 0
            || matches!(
                span[i - 1],
                b' ' | b'\t' | b'\n' | b'\r' | b'/' | b'"' | b'\''
            );
        if boundary && span[i..i + n].eq_ignore_ascii_case(attr) {
            let mut j = i + n;
            while j < span.len() && span[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < span.len() && span[j] == b'=' {
                j += 1;
                while j < span.len() && span[j].is_ascii_whitespace() {
                    j += 1;
                }
                let (start, end) = match span.get(j) {
                    Some(&q) if q == b'"' || q == b'\'' => {
                        let mut e = j + 1;
                        while e < span.len() && span[e] != q {
                            e += 1;
                        }
                        (j + 1, e)
                    }
                    Some(_) => {
                        let mut e = j;
                        while e < span.len() && !span[e].is_ascii_whitespace() {
                            e += 1;
                        }
                        (j, e)
                    }
                    None => (j, j),
                };
                let value = &span[start..end];
                if attr == b"class" {
                    for tok in value.split(u8::is_ascii_whitespace) {
                        if !tok.is_empty() {
                            set.insert(tok.to_vec());
                        }
                    }
                } else if !value.is_empty() {
                    set.insert(value.to_vec());
                }
                i = end.max(i + 1);
                continue;
            }
        }
        i += 1;
    }
}

/// The same static-state prefilter for one externally linked stylesheet: `html` is the (normalised) document
/// whose tag/class/id census decides which rules are provably unmatchable. Folds off-canvas drawers and
/// screen-reader-only text to `display:none` and drops false `@media` blocks, exactly as the data-sheet path does.
#[must_use]
pub fn prefilter_linked_sheet_for_basic(
    html: &[u8],
    css: &[u8],
    viewport_width_px: u32,
) -> (Vec<u8>, PrefilterStats) {
    let census = census_of(html);
    let (out, kept, dropped, offcanvas, vishidden, media_dropped) =
        prefilter_css(css, &census, viewport_width_px);
    let stats = PrefilterStats {
        sheets_touched: 1,
        rules_kept: kept,
        rules_dropped: dropped,
        offcanvas_static: offcanvas,
        visually_hidden_folded: vishidden,
        media_blocks_dropped: media_dropped,
    };
    (out, stats)
}

/// Prefilter `data:text/css;base64,` sheets embedded in the document:
/// decode, drop every rule whose comma-list selectors ALL carry a
/// rightmost key (tag/class/id) provably absent from the document census,
/// re-encode and splice back. Conservative: any selector part whose key
/// cannot be extracted cleanly keeps the whole rule. Cuts the pinned
/// match-work budget's rule list without touching the engine.
/// BASIC-mode intake approximation; drops are counted.
#[must_use]
pub fn prefilter_data_sheets_for_basic(
    input: &[u8],
    viewport_width_px: u32,
) -> (Vec<u8>, PrefilterStats) {
    const MARK: &[u8] = b"data:text/css";
    let census = census_of(input);
    let mut out = Vec::with_capacity(input.len());
    let mut stats = PrefilterStats::default();
    let mut i = 0usize;
    while i < input.len() {
        if input[i] == b'd'
            && input[i..].len() >= MARK.len()
            && input[i..i + MARK.len()].eq_ignore_ascii_case(MARK)
        {
            // header until ',' (bounded: no quote allowed inside)
            let mut j = i + MARK.len();
            while j < input.len() && input[j] != b',' && input[j] != b'"' && input[j] != b'\'' {
                j += 1;
            }
            if j < input.len()
                && input[j] == b','
                && input[i + MARK.len()..j]
                    .windows(6)
                    .any(|w| w.eq_ignore_ascii_case(b"base64"))
            {
                let mut k = j + 1;
                while k < input.len()
                    && matches!(input[k], b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'+' | b'/' | b'=')
                {
                    k += 1;
                }
                let payload = &input[j + 1..k];
                if let Some(css) = b64_decode(payload) {
                    let (filtered, kept, dropped, off, vh, md) =
                        prefilter_css(&css, &census, viewport_width_px);
                    stats.rules_kept += kept;
                    stats.rules_dropped += dropped;
                    stats.offcanvas_static += off;
                    stats.visually_hidden_folded += vh;
                    stats.media_blocks_dropped += md;
                    if dropped > 0 || off > 0 || vh > 0 || md > 0 {
                        stats.sheets_touched += 1;
                        out.extend_from_slice(&input[i..=j]);
                        out.extend_from_slice(&b64_encode(&filtered));
                        i = k;
                        continue;
                    }
                }
            }
        }
        out.push(input[i]);
        i += 1;
    }
    (out, stats)
}

/// Filter one stylesheet: drop provably unmatchable plain rules, recurse
/// into @media/@supports/@layer, copy everything else verbatim
/// (comments, @keyframes, @font-face, strings all preserved).
fn prefilter_css(
    css: &[u8],
    census: &Census,
    viewport_width_px: u32,
) -> (Vec<u8>, usize, usize, usize, usize, usize) {
    prefilter_css_at(css, census, viewport_width_px, 0)
}

/// `depth` counts the grouping rules around `css`. A sheet decides how many
/// there are, and this calls itself for each, so it stops where the engine's
/// own parser does: filtering a block the engine never opens gains nothing.
#[expect(clippy::too_many_lines)]
fn prefilter_css_at(
    css: &[u8],
    census: &Census,
    viewport_width_px: u32,
    depth: usize,
) -> (Vec<u8>, usize, usize, usize, usize, usize) {
    let group_is_read = depth < crate::style_syntax::MAX_DEPTH;
    let mut out = Vec::with_capacity(css.len());
    let (mut kept, mut dropped, mut offcanvas, mut vishidden, mut media_dropped) =
        (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut i = 0usize;
    while i < css.len() {
        // comments and strings pass through
        if css[i..].starts_with(b"/*") {
            let mut j = i + 2;
            while j + 1 < css.len() && !css[j..].starts_with(b"*/") {
                j += 1;
            }
            let end = (j + 2).min(css.len());
            out.extend_from_slice(&css[i..end]);
            i = end;
            continue;
        }
        if css[i] == b'"' || css[i] == b'\'' {
            let q = css[i];
            let mut j = i + 1;
            while j < css.len() && css[j] != q && css[j] != b'\n' {
                if css[j] == b'\\' {
                    j += 1;
                }
                j += 1;
            }
            let end = (j + 1).min(css.len());
            out.extend_from_slice(&css[i..end]);
            i = end;
            continue;
        }
        // read a prelude to the next top-level '{' (tracking strings/comments/parens)
        let mut j = i;
        let mut parens = 0i32;
        let mut found = false;
        while j < css.len() {
            if css[j..].starts_with(b"/*") {
                let mut m = j + 2;
                while m + 1 < css.len() && !css[m..].starts_with(b"*/") {
                    m += 1;
                }
                j = (m + 2).min(css.len());
                continue;
            }
            match css[j] {
                b'"' | b'\'' => {
                    let q = css[j];
                    j += 1;
                    while j < css.len() && css[j] != q && css[j] != b'\n' {
                        if css[j] == b'\\' {
                            j += 1;
                        }
                        j += 1;
                    }
                }
                b'(' => parens += 1,
                b')' => parens -= 1,
                b'{' if parens == 0 => {
                    found = true;
                    break;
                }
                b'}' if parens == 0 => {
                    // stray close: copy through it
                    j += 1;
                    break;
                }
                _ => {}
            }
            j += 1;
        }
        if !found {
            out.extend_from_slice(&css[i..]);
            break;
        }
        let prelude = &css[i..j];
        // find the block end (matching '}')
        let mut open = 1i32;
        let mut e = j + 1;
        while e < css.len() && open > 0 {
            if css[e..].starts_with(b"/*") {
                let mut m = e + 2;
                while m + 1 < css.len() && !css[m..].starts_with(b"*/") {
                    m += 1;
                }
                e = (m + 2).min(css.len());
                continue;
            }
            match css[e] {
                b'"' | b'\'' => {
                    let q = css[e];
                    e += 1;
                    while e < css.len() && css[e] != q && css[e] != b'\n' {
                        if css[e] == b'\\' {
                            e += 1;
                        }
                        e += 1;
                    }
                }
                b'{' => open += 1,
                b'}' => open -= 1,
                _ => {}
            }
            e += 1;
        }
        let block = &css[j + 1..e.saturating_sub(1).max(j + 1)];
        let head: Vec<u8> = prelude.iter().map(u8::to_ascii_lowercase).collect();
        let head_trim: Vec<u8> = head
            .iter()
            .copied()
            .filter(|b| !b.is_ascii_whitespace())
            .collect();
        let recurse = [
            b"@media".as_slice(),
            b"@supports".as_slice(),
            b"@layer".as_slice(),
        ]
        .iter()
        .any(|p| head_trim.starts_with(p));
        if head_trim.starts_with(b"@media") {
            if std::env::var_os("KOBO_DUMP_MEDIA").is_some() {
                eprintln!(
                    "MEDIA width={viewport_width_px} drop={} prelude={}",
                    media_block_can_never_match(prelude, viewport_width_px),
                    String::from_utf8_lossy(prelude)
                );
            }
            if media_block_can_never_match(prelude, viewport_width_px) {
                // The style engine's own evaluator says this block can never match at the width we
                // are about to lay out at: drop it whole instead of letting its rules apply
                // unconditionally. Any other answer keeps it, so the decision about an undecidable
                // query stays in one place - the engine that will also see the block.
                media_dropped += 1;
            } else if !group_is_read {
                out.extend_from_slice(&css[i..e]);
            } else {
                let (inner, k2, d2, o2, v2, m2) =
                    prefilter_css_at(block, census, viewport_width_px, depth + 1);
                kept += k2;
                dropped += d2;
                offcanvas += o2;
                vishidden += v2;
                media_dropped += m2;
                out.extend_from_slice(prelude);
                out.push(b'{');
                out.extend_from_slice(&inner);
                out.push(b'}');
            }
        } else if head_trim.starts_with(b"@") && recurse && group_is_read {
            let (inner, k2, d2, o2, v2, m2) =
                prefilter_css_at(block, census, viewport_width_px, depth + 1);
            kept += k2;
            dropped += d2;
            offcanvas += o2;
            vishidden += v2;
            media_dropped += m2;
            out.extend_from_slice(prelude);
            out.push(b'{');
            out.extend_from_slice(&inner);
            out.push(b'}');
        } else if head_trim.starts_with(b"@") {
            out.extend_from_slice(&css[i..e]);
        } else if rule_droppable(prelude, census) {
            dropped += 1;
        } else {
            kept += 1;
            if has_offcanvas_transform(block) {
                // JS-revealed drawers are hidden in the page's static
                // initial state at any viewport width, so display:none
                // matches the sighted rendering (in-flow demotion
                // dumped the docs drawer over the page top).
                out.extend_from_slice(prelude);
                out.push(b'{');
                out.extend_from_slice(block);
                out.extend_from_slice(b";display:none}");
                offcanvas += 1;
            } else if has_visually_hidden_pattern(block) {
                out.extend_from_slice(prelude);
                out.push(b'{');
                out.extend_from_slice(block);
                out.extend_from_slice(b";display:none}");
                vishidden += 1;
            } else {
                out.extend_from_slice(&css[i..e]);
            }
        }
        i = e;
    }
    (out, kept, dropped, offcanvas, vishidden, media_dropped)
}

/// One answer to "does this `@media` prelude match at this width": the style engine's own
/// evaluator, called here rather than reimplemented. A second implementation of the same spec
/// question can only disagree with the first, and a prefilter that guesses differently from the
/// engine applies or drops whole blocks the engine would have decided the other way.
fn media_block_can_never_match(prelude: &[u8], viewport_width_px: u32) -> bool {
    let Ok(text) = std::str::from_utf8(prelude) else {
        return false;
    };
    let trimmed = text.trim_start();
    let Some(head) = trimmed.get(..6) else {
        return false;
    };
    if !head.eq_ignore_ascii_case("@media") {
        return false;
    }
    let condition = &trimmed[6..];
    matches!(
        crate::media_query::evaluate(
            condition,
            crate::media_query::MediaContext::new(viewport_width_px)
        ),
        crate::style_syntax::MediaFit::Skip
    )
}

/// True for the classic screen-reader-only rule: an absolutely
/// positioned 1px box with overflow:hidden. Without overflow clipping
/// the text paints as a one-character-wide column.
fn has_visually_hidden_pattern(block: &[u8]) -> bool {
    let lower: Vec<u8> = block
        .iter()
        .map(u8::to_ascii_lowercase)
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    let has = |needle: &[u8]| lower.windows(needle.len()).any(|w| w == needle);
    has(b"position:absolute") && has(b"width:1px") && has(b"height:1px") && has(b"overflow:hidden")
}

/// True when a rule both positions itself (fixed or absolute) and
/// transforms itself fully off-canvas on one axis: a translate whose
/// first percentage argument is -100% or beyond. These are JS-revealed
/// drawers/menus; with no transform support the element would paint
/// over the page, so the caller demotes it to static flow.
fn has_offcanvas_transform(block: &[u8]) -> bool {
    const PATTERNS: &[&[u8]] = &[
        b"translatex(calc(-100%",
        b"translatex(-100%",
        b"translate(calc(-100%",
        b"translate(-100%",
        b"translatey(calc(-100%",
        b"translatey(-100%",
        b"translate3d(calc(-100%",
        b"translate3d(-100%",
        b"translatex(calc(100%",
        b"translatex(100%",
        b"translate3d(calc(100%",
        b"translate3d(100%",
    ];
    let lower: Vec<u8> = block
        .iter()
        .map(u8::to_ascii_lowercase)
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    let positioned = lower
        .windows(b"position:fixed".len())
        .any(|w| w == b"position:fixed".as_slice())
        || lower
            .windows(b"position:absolute".len())
            .any(|w| w == b"position:absolute".as_slice());
    if !positioned {
        return false;
    }
    PATTERNS
        .iter()
        .any(|p| lower.windows(p.len()).any(|w| w == *p))
}

/// True when every comma-part of the selector list has a rightmost key
/// provably absent from the census. Any doubt keeps the rule.
fn rule_droppable(prelude: &[u8], census: &Census) -> bool {
    // split on top-level commas (outside [] and ())
    let mut parts: Vec<&[u8]> = Vec::new();
    let mut start = 0usize;
    let (mut br, mut pa) = (0i32, 0i32);
    for (idx, &b) in prelude.iter().enumerate() {
        match b {
            b'[' => br += 1,
            b']' => br -= 1,
            b'(' => pa += 1,
            b')' => pa -= 1,
            b',' if br == 0 && pa == 0 => {
                parts.push(&prelude[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    parts.push(&prelude[start..]);
    if parts.iter().any(|p| p.iter().all(u8::is_ascii_whitespace)) {
        return false; // an empty part: malformed, keep
    }
    parts.iter().all(|p| match rightmost_key(p) {
        Some(Key::Tag(t)) => !census.tags.contains(&t),
        Some(Key::Class(c)) => !census.classes.contains(&c),
        Some(Key::Id(i)) => !census.ids.contains(&i),
        None => false,
    })
}

enum Key {
    Tag(Vec<u8>),
    Class(Vec<u8>),
    Id(Vec<u8>),
}

/// Extract a sufficient-condition key from the rightmost compound of one
/// selector part. None means unknown (keep the rule). Pseudos with parens
/// (:not/:is/:where/:has), namespaces, escapes and combinators inside the
/// compound all yield None.
#[expect(clippy::too_many_lines)]
fn rightmost_key(part: &[u8]) -> Option<Key> {
    let mut part = part;
    while let Some((&b, rest)) = part.split_first() {
        if b.is_ascii_whitespace() {
            part = rest;
        } else {
            break;
        }
    }
    while let Some((&b, rest)) = part.split_last() {
        if b.is_ascii_whitespace() {
            part = rest;
        } else {
            break;
        }
    }
    if part.is_empty() {
        return None;
    }
    // rightmost compound: after the last top-level combinator
    let (mut br, mut pa) = (0i32, 0i32);
    let mut last_break = 0usize;
    let mut prev: Option<u8> = None;
    for (idx, &b) in part.iter().enumerate() {
        match b {
            b'[' => br += 1,
            b']' => br -= 1,
            b'(' => pa += 1,
            b')' => pa -= 1,
            b'>' | b'+' | b'~' if br == 0 && pa == 0 => last_break = idx + 1,
            b' ' | b'\t' | b'\n' | b'\r' if br == 0 && pa == 0 => {
                if prev.is_some_and(|p| {
                    !matches!(p, b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'+' | b'~')
                }) {
                    last_break = idx;
                }
            }
            _ => {}
        }
        prev = Some(b);
    }
    let compound = &part[last_break..];
    // strip attribute selectors and simple pseudos; bail on parens or escapes
    let mut clean: Vec<u8> = Vec::with_capacity(compound.len());
    let mut i = 0usize;
    while i < compound.len() {
        match compound[i] {
            b'[' => {
                let mut d = 1i32;
                i += 1;
                while i < compound.len() && d > 0 {
                    match compound[i] {
                        b'[' => d += 1,
                        b']' => d -= 1,
                        _ => {}
                    }
                    i += 1;
                }
            }
            b':' => {
                i += 1;
                if i < compound.len() && compound[i] == b':' {
                    i += 1;
                }
                while i < compound.len()
                    && (compound[i].is_ascii_alphanumeric() || compound[i] == b'-')
                {
                    i += 1;
                }
                if i < compound.len() && compound[i] == b'(' {
                    // Functional pseudo: its arguments impose their own
                    // requirements, but the outer compound's own key is
                    // still a sufficient condition on the element, so skip
                    // the balanced group rather than bailing out.
                    let mut d = 1i32;
                    i += 1;
                    while i < compound.len() && d > 0 {
                        match compound[i] {
                            b'(' => d += 1,
                            b')' => d -= 1,
                            b'\\' => return None,
                            _ => {}
                        }
                        i += 1;
                    }
                }
            }
            b'(' | b'\\' | b'|' => return None,
            b => {
                clean.push(b);
                i += 1;
            }
        }
    }
    // scan the cleaned compound: leading tag or *, then .class / #id chunks
    let clean: Vec<u8> = clean
        .into_iter()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if clean.is_empty() {
        return None;
    }
    let mut idx = 0usize;
    let mut tag: Option<Vec<u8>> = None;
    if clean[0] != b'.' && clean[0] != b'#' && clean[0] != b'*' {
        let s = idx;
        while idx < clean.len() && (clean[idx].is_ascii_alphanumeric() || clean[idx] == b'-') {
            idx += 1;
        }
        tag = Some(clean[s..idx].iter().map(u8::to_ascii_lowercase).collect());
    } else if clean[0] == b'*' {
        idx += 1;
    }
    let mut class: Option<Vec<u8>> = None;
    let mut id: Option<Vec<u8>> = None;
    while idx < clean.len() {
        let mark = clean[idx];
        if mark != b'.' && mark != b'#' {
            return None; // unexpected residue: keep
        }
        idx += 1;
        let s = idx;
        while idx < clean.len()
            && (clean[idx].is_ascii_alphanumeric() || matches!(clean[idx], b'-' | b'_'))
        {
            idx += 1;
        }
        if s == idx {
            return None;
        }
        let v = clean[s..idx].to_vec();
        if mark == b'.' {
            class = Some(v);
        } else {
            id = Some(v);
        }
    }
    if let Some(i) = id {
        return Some(Key::Id(i));
    }
    if let Some(c) = class {
        return Some(Key::Class(c));
    }
    if let Some(t) = tag {
        if !t.is_empty() {
            return Some(Key::Tag(t));
        }
    }
    None
}

fn b64_decode(input: &[u8]) -> Option<Vec<u8>> {
    fn sextet(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let mut out = Vec::with_capacity(input.len() / 4 * 3);
    let mut chunks = input.chunks(4);
    for chunk in &mut chunks {
        if chunk.len() < 4 {
            if chunk.iter().all(|&b| b == b'=') || chunk.is_empty() {
                break;
            }
            return None;
        }
        let pad = chunk
            .iter()
            .copied()
            .map(|b| usize::from(b == b'='))
            .sum::<usize>();
        if pad > 2 || (pad > 0 && !chunk[4 - pad..].iter().all(|&b| b == b'=')) {
            return None;
        }
        let mut acc: u32 = 0;
        for (pos, &b) in chunk.iter().enumerate() {
            let v = if b == b'=' { 0 } else { sextet(b)? };
            acc |= u32::from(v) << (18 - 6 * pos);
        }
        let [_, high, mid, low] = acc.to_be_bytes();
        out.push(high);
        if pad < 2 {
            out.push(mid);
        }
        if pad < 1 {
            out.push(low);
        }
    }
    Some(out)
}

fn b64_encode(input: &[u8]) -> Vec<u8> {
    const ALPHA: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let acc = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHA[(acc >> 18) as usize & 63]);
        out.push(ALPHA[(acc >> 12) as usize & 63]);
        out.push(if chunk.len() > 1 {
            ALPHA[(acc >> 6) as usize & 63]
        } else {
            b'='
        });
        out.push(if chunk.len() > 2 {
            ALPHA[acc as usize & 63]
        } else {
            b'='
        });
    }
    out
}

fn push_escaped(out: &mut Vec<u8>, text: &[u8]) {
    for &b in text {
        match b {
            b'&' => out.extend_from_slice(b"&amp;"),
            b'<' => out.extend_from_slice(b"&lt;"),
            b'>' => out.extend_from_slice(b"&gt;"),
            _ => out.push(b),
        }
    }
}

/// Intrinsic (width, height) of a data-URI image, from the first decoded
/// bytes. PNG (IHDR), GIF (header), BMP and JPEG (SOF scan in the first
/// 64KB of payload). Anything else is None (caller falls back to alt).
pub(crate) fn parse_data_image(uri: &[u8]) -> Option<(u32, u32)> {
    let comma = uri.iter().position(|&b| b == b',')?;
    let head = &uri[..comma];
    if !head.windows(6).any(|w| w.eq_ignore_ascii_case(b"base64")) {
        return None;
    }
    let payload = &uri[comma + 1..];
    let take = payload.len().min(1 << 16);
    let raw = b64_decode(&payload[..take])?;
    if raw.len() >= 26 && raw.starts_with(b"\x89PNG\r\n\x1a\n") {
        let w = u32::from_be_bytes([raw[16], raw[17], raw[18], raw[19]]);
        let h = u32::from_be_bytes([raw[20], raw[21], raw[22], raw[23]]);
        return Some((w, h));
    }
    if raw.len() >= 10 && raw.starts_with(b"GIF8") {
        let w = u32::from(u16::from_le_bytes([raw[6], raw[7]]));
        let h = u32::from(u16::from_le_bytes([raw[8], raw[9]]));
        return Some((w, h));
    }
    if raw.len() >= 26 && raw.starts_with(b"BM") {
        let w = u32::from_le_bytes([raw[18], raw[19], raw[20], raw[21]]);
        let h = u32::from_le_bytes([raw[22], raw[23], raw[24], raw[25]]) & 0x7fff_ffff;
        return Some((w, h));
    }
    // SVG: decoded text; intrinsic size from width/height attributes,
    // else the viewBox. Wiki icons ship as base64 SVG.
    if raw.starts_with(b"<svg") || raw.starts_with(b"<?xml") || raw.starts_with(b"<SVG") {
        if let Some(at) = raw.windows(4).position(|w| w.eq_ignore_ascii_case(b"<svg")) {
            let tag_end = raw[at..]
                .iter()
                .position(|c| *c == b'>')
                .map_or(raw.len(), |e| at + e);
            let tag = &raw[at..tag_end];
            let w = extract_attr(tag, b"width").and_then(attr_num);
            let h = extract_attr(tag, b"height").and_then(attr_num);
            if let (Some(w), Some(h)) = (w, h) {
                if w > 0 && h > 0 {
                    return Some((w, h));
                }
            }
            if let Some(vb) = extract_attr(tag, b"viewBox") {
                let nums: Vec<u32> = vb
                    .split(|c: &u8| !c.is_ascii_digit())
                    .filter(|t| !t.is_empty())
                    .filter_map(|t| std::str::from_utf8(t).ok()?.parse::<u32>().ok())
                    .collect();
                if nums.len() >= 4 && nums[2] > 0 && nums[3] > 0 {
                    return Some((nums[2], nums[3]));
                }
            }
        }
        return None;
    }
    // WebP RIFF: VP8 (lossy) / VP8L (lossless) / VP8X (extended canvas).
    if raw.len() >= 30 && &raw[..4] == b"RIFF" && &raw[8..12] == b"WEBP" {
        let kind = &raw[12..16];
        if kind == b"VP8X" {
            let w = 1 + u32::from_le_bytes([raw[24], raw[25], raw[26], 0]);
            let h = 1 + u32::from_le_bytes([raw[27], raw[28], raw[29], 0]);
            if w > 0 && h > 0 {
                return Some((w, h));
            }
        } else if kind == b"VP8 " {
            if raw[23] == 0x9D && raw[24] == 0x01 && raw[25] == 0x2A {
                let w = u32::from(u16::from_le_bytes([raw[26], raw[27]]) & 0x3FFF);
                let h = u32::from(u16::from_le_bytes([raw[28], raw[29]]) & 0x3FFF);
                if w > 0 && h > 0 {
                    return Some((w, h));
                }
            }
        } else if kind == b"VP8L" && raw.len() >= 25 && raw[20] == 0x2F {
            let bits = u32::from_le_bytes([raw[21], raw[22], raw[23], raw[24]]);
            let w = (bits & 0x3FFF) + 1;
            let h = ((bits >> 14) & 0x3FFF) + 1;
            if w > 0 && h > 0 {
                return Some((w, h));
            }
        }
        return None;
    }
    if raw.len() >= 4 && raw[0] == 0xff && raw[1] == 0xd8 {
        let mut i = 2usize;
        while i + 9 < raw.len() {
            if raw[i] != 0xff {
                i += 1;
                continue;
            }
            let marker = raw[i + 1];
            if (0xc0..=0xc3).contains(&marker) || (0xc5..=0xc7).contains(&marker) {
                let h = u32::from(u16::from_be_bytes([raw[i + 5], raw[i + 6]]));
                let w = u32::from(u16::from_be_bytes([raw[i + 7], raw[i + 8]]));
                return Some((w, h));
            }
            let seg = u16::from_be_bytes([raw[i + 2], raw[i + 3]]) as usize;
            if seg < 2 {
                return None;
            }
            i += 2 + seg;
        }
    }
    None
}

/// Byte offset of the `</name` close tag at or after `from`, or the
/// input length when unclosed.
fn find_close(input: &[u8], from: usize, name: &[u8]) -> usize {
    let mut i = from;
    while i + name.len() + 2 < input.len() {
        if input[i] == b'<'
            && input[i + 1] == b'/'
            && input[i + 2..].starts_with(name)
            && matches!(
                input.get(i + 2 + name.len()),
                Some(b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'/')
            )
        {
            return i;
        }
        i += 1;
    }
    input.len()
}

/// First index past the close tag starting at `close` (or input length).
fn skip_close(input: &[u8], close: usize) -> usize {
    if close >= input.len() {
        return input.len();
    }
    let mut i = close;
    while i < input.len() && input[i] != b'>' {
        i += 1;
    }
    (i + 1).min(input.len())
}

/// Attribute presence, including HTML boolean/empty/unquoted forms.
/// Walk complete values so attribute-looking text inside quotes is data.
fn has_html_attribute(tag: &[u8], wanted: &[u8]) -> bool {
    html_attribute(tag, wanted).is_some()
}

fn html_attribute<'a>(tag: &'a [u8], wanted: &[u8]) -> Option<&'a [u8]> {
    let mut i = 1;
    while i < tag.len() && !tag[i].is_ascii_whitespace() && tag[i] != b'>' {
        i += 1;
    }
    while i < tag.len() {
        while i < tag.len() && (tag[i].is_ascii_whitespace() || tag[i] == b'/') {
            i += 1;
        }
        if i == tag.len() || tag[i] == b'>' {
            break;
        }
        let start = i;
        while i < tag.len()
            && !tag[i].is_ascii_whitespace()
            && !matches!(tag[i], b'=' | b'>' | b'/')
        {
            i += 1;
        }
        let mut value = &tag[0..0];
        let found = tag[start..i].eq_ignore_ascii_case(wanted);
        while i < tag.len() && tag[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < tag.len() && tag[i] == b'=' {
            i += 1;
            while i < tag.len() && tag[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < tag.len() && matches!(tag[i], b'\'' | b'"') {
                let quote = tag[i];
                i += 1;
                let begin = i;
                while i < tag.len() && tag[i] != quote {
                    i += 1;
                }
                value = &tag[begin..i];
                if i < tag.len() {
                    i += 1;
                }
            } else {
                let begin = i;
                while i < tag.len() && !tag[i].is_ascii_whitespace() && tag[i] != b'>' {
                    i += 1;
                }
                value = &tag[begin..i];
            }
        } else if start == i {
            i += 1;
        }
        if found {
            return Some(value);
        }
    }
    None
}

/// Text of the selected (else first) <option> in a <select> body's
/// bytes. Option text runs to the next <option/<optgroup/</select.
fn selected_option_text(inner: &[u8]) -> Option<Vec<u8>> {
    let mut options: Vec<(bool, Vec<u8>)> = Vec::new();
    let mut i = 0usize;
    while i < inner.len() {
        if inner[i] == b'<'
            && inner[i + 1..].starts_with(b"option")
            && matches!(
                inner.get(i + 7),
                Some(b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'/')
            )
        {
            let mut j = i + 1;
            let mut quote: Option<u8> = None;
            while j < inner.len() {
                match (quote, inner[j]) {
                    (None, b'"') => quote = Some(b'"'),
                    (None, b'\'') => quote = Some(b'\''),
                    (Some(q), c) if c == q => quote = None,
                    (None, b'>') => break,
                    _ => {}
                }
                j += 1;
            }
            let tag = &inner[i..j.min(inner.len())];
            let selected = has_html_attribute(tag, b"selected");
            // text until next <option, <optgroup or end
            let mut k = j + 1;
            while k < inner.len() {
                if inner[k] == b'<'
                    && (inner[k + 1..].starts_with(b"option")
                        || inner[k + 1..].starts_with(b"optgroup")
                        || (inner[k + 1..].starts_with(b"/")
                            && inner[k + 2..].starts_with(b"option")))
                {
                    break;
                }
                k += 1;
            }
            let mut text: Vec<u8> = inner[j + 1..k.min(inner.len())].to_vec();
            while let Some((&b, rest)) = text.split_first() {
                if b.is_ascii_whitespace() {
                    text = rest.to_vec();
                } else {
                    break;
                }
            }
            while let Some((&b, rest)) = text.split_last() {
                if b.is_ascii_whitespace() {
                    text = rest.to_vec();
                } else {
                    break;
                }
            }
            options.push((selected, text));
            i = k;
            continue;
        }
        i += 1;
    }
    options
        .iter()
        .find(|(s, _)| *s)
        .or_else(|| options.first())
        .map(|(_, t)| t.clone())
        .filter(|t| !t.is_empty())
}

/// Raw value of the first occurrence of an attribute in a tag's bytes,
/// if present and non-empty. Case-sensitive on the lowercase attribute
/// name; callers lowercase the tag first if they need insensitivity.
/// Parse a numeric attribute value ("120", "120px") as pixels.
fn attr_num(v: &[u8]) -> Option<u32> {
    let end = v
        .iter()
        .position(|c| !c.is_ascii_digit())
        .unwrap_or(v.len());
    if end == 0 {
        return None;
    }
    std::str::from_utf8(&v[..end]).ok()?.parse().ok()
}

/// Decode the small HTML entity set that matters inside attribute
/// values before the text is re-escaped for emission. Numeric decimal
/// references in the ASCII range are handled too; anything unknown is
/// left as-is.
fn decode_attr_entities(v: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len());
    let mut i = 0usize;
    while i < v.len() {
        if v[i] == b'&' {
            if let Some(semi) = v[i..].iter().position(|&c| c == b';').map(|p| i + p) {
                if semi - i <= 10 {
                    let ent = &v[i + 1..semi];
                    let decoded: Option<u8> = match ent {
                        b"amp" => Some(b'&'),
                        b"lt" => Some(b'<'),
                        b"gt" => Some(b'>'),
                        b"quot" => Some(b'"'),
                        b"apos" => Some(b'\''),
                        b"nbsp" => Some(b' '),
                        _ if ent.first() == Some(&b'#') => std::str::from_utf8(&ent[1..])
                            .ok()
                            .and_then(|d| d.parse::<u32>().ok())
                            .and_then(|n| u8::try_from(n).ok())
                            .filter(|&n| n >= 0x20),
                        _ => None,
                    };
                    if let Some(c) = decoded {
                        out.push(c);
                        i = semi + 1;
                        continue;
                    }
                }
            }
        }
        out.push(v[i]);
        i += 1;
    }
    out
}

fn extract_attr<'a>(tag: &'a [u8], attr: &[u8]) -> Option<&'a [u8]> {
    html_attribute(tag, attr).filter(|v| !v.is_empty())
}

/// Paint a best-effort partial page. The returned stats MUST travel with any
/// image produced from the list: a nonzero skip census or `output_truncated`
/// marks the render partial.
///
/// # Errors
/// Fails only on invalid viewport or an unpaintable root (no boxes); partial
/// results always return Ok with their census.
/// BASIC page paint with generic font families: sans-serif and monospace
/// blocks use the supplied faces, everything else uses `serif`. Inline
/// family mixing flattens to the block family (counted approximation).
pub fn paint_basic_page_families<F: FontProvider>(
    tree: &BoxTree,
    viewport_width: u32,
    viewport_height: u32,
    serif: &F,
    sans: &F,
    mono: &F,
) -> Result<(Vec<Command>, PartialStats, i64), &'static str> {
    paint_families(
        tree,
        viewport_width,
        Canvas::Fixed(viewport_height),
        serif,
        sans,
        mono,
    )
}

enum Canvas {
    Fixed(u32),
    Column(u32),
}

/// Paint an unpaginated column once and size the root background to the
/// measured height, capped by the caller. The viewport width determines
/// layout. The column height is only needed for the canvas fill.
///
/// # Errors
/// Rejects a zero width or height limit and invalid roots.
pub fn paint_basic_column_families<F: FontProvider>(
    tree: &BoxTree,
    viewport_width: u32,
    height_limit: u32,
    serif: &F,
    sans: &F,
    mono: &F,
) -> Result<(Vec<Command>, PartialStats, i64), &'static str> {
    paint_families(
        tree,
        viewport_width,
        Canvas::Column(height_limit),
        serif,
        sans,
        mono,
    )
}

fn paint_families<F: FontProvider>(
    tree: &BoxTree,
    viewport_width: u32,
    extent: Canvas,
    serif: &F,
    sans: &F,
    mono: &F,
) -> Result<(Vec<Command>, PartialStats, i64), &'static str> {
    let viewport_height = match extent {
        Canvas::Fixed(h) => h,
        Canvas::Column(0) => return Err("viewport"),
        Canvas::Column(_) => 1,
    };
    if viewport_width == 0 || viewport_height == 0 {
        return Err("viewport");
    }
    if tree.roots.len() != 1 || tree.roots[0] >= tree.boxes.len() {
        return Err("root");
    }
    // Glyph advances let a flex item whose width is auto take its intrinsic size. Without them
    // such an item is refused and counted, never guessed; see box_tree::flex_intrinsic_refusals.
    let mut measure = |character: char,
                       size: u32,
                       bold: bool,
                       family: Option<crate::computed_style::GenericFamily>| {
        let face = match family {
            Some(crate::computed_style::GenericFamily::SansSerif) => sans,
            Some(crate::computed_style::GenericFamily::Monospace) => mono,
            _ => serif,
        };
        face.advance(character, size, bold)
    };
    let widths = WidthPass::from_boxes_with_measurer(tree, viewport_width, Some(&mut measure));
    let mut painter = Painter {
        tree,
        font: serif,
        font_sans: Some(sans),
        font_mono: Some(mono),
        widths,
        stats: PartialStats::default(),
        visits: 0,
        border_segments: 0,
        table_stack_depth: 0,
        table_outer_width: 0,
        table_measure_depth: 0,
        viewport_w: i64::from(viewport_width),
        viewport_h: if let Canvas::Fixed(h) = extent {
            Some(h)
        } else {
            None
        },
        flex_stretch_bg: None,
        containing_height: None,
        flex_measure_depth: 0,
        measure_depth_skips: std::collections::HashSet::new(),
        measure_cache: std::collections::HashMap::new(),
        cell_baseline_capture: None,
    };
    painter.stats.intake_truncated = tree.truncated;
    if tree.generated_pseudo_skips > 0 {
        *painter
            .stats
            .skips
            .entry("generated-pseudo-skipped")
            .or_insert(0) += tree.generated_pseudo_skips;
    }
    let mut list: Vec<Command> = Vec::new();
    let root = tree.roots[0];
    let canvas = tree.canvas_background();
    if let Some(color) = canvas {
        list.push(Command::Fill {
            rect: Rect {
                x: 0,
                y: 0,
                width: viewport_width,
                height: viewport_height,
            },
            color: rgb(color),
            source: Source {
                node: tree.boxes[root].source,
                action: None,
                text_range: None,
            },
        });
    }
    // The canvas background reaches the viewport edges. The root box itself
    // still participates in normal width and margin resolution.
    let style = tree.boxes[root].style;
    let (left, width, _) = painter.block_child_hgeom(root, viewport_width);
    let top = painter.margin_px_el(root, style.margin_top, viewport_width);
    let bottom = painter.margin_px_el(root, style.margin_bottom, viewport_width);
    let content_h = painter
        .layout_block(root, left, top, width, &mut list, (0, 0))
        .saturating_add(top)
        .saturating_add(bottom);
    let h = if content_h > 0 {
        content_h
    } else {
        i64::from(viewport_height)
    };
    if let (Canvas::Column(limit), Some(_)) = (extent, canvas) {
        if let Some(Command::Fill { rect, .. }) = list.first_mut() {
            rect.height = u32::try_from(h).unwrap_or(limit).min(limit);
        }
    }
    for _ in 0..painter.measure_depth_skips.len() {
        painter.stats.approx("flex-row-measure-depth-skipped");
    }
    Ok((list, painter.stats, h))
}

/// # Errors
/// Returns an error for an empty viewport or an invalid root.
pub fn paint_basic_page(
    tree: &BoxTree,
    viewport_width: u32,
    viewport_height: u32,
    font: &impl FontProvider,
) -> Result<(Vec<Command>, PartialStats, i64), &'static str> {
    if viewport_width == 0 || viewport_height == 0 {
        return Err("viewport");
    }
    if tree.roots.len() != 1 || tree.roots[0] >= tree.boxes.len() {
        return Err("root");
    }
    let mut measure =
        |character: char,
         size: u32,
         bold: bool,
         _family: Option<crate::computed_style::GenericFamily>| {
            font.advance(character, size, bold)
        };
    let widths = WidthPass::from_boxes_with_measurer(tree, viewport_width, Some(&mut measure));
    let mut painter = Painter {
        tree,
        font,
        font_sans: None,
        font_mono: None,
        widths,
        stats: PartialStats::default(),
        visits: 0,
        border_segments: 0,
        table_stack_depth: 0,
        table_outer_width: 0,
        table_measure_depth: 0,
        viewport_w: i64::from(viewport_width),
        viewport_h: Some(viewport_height),
        flex_stretch_bg: None,
        containing_height: None,
        flex_measure_depth: 0,
        measure_depth_skips: std::collections::HashSet::new(),
        measure_cache: std::collections::HashMap::new(),
        cell_baseline_capture: None,
    };
    painter.stats.intake_truncated = tree.truncated;
    if tree.generated_pseudo_skips > 0 {
        *painter
            .stats
            .skips
            .entry("generated-pseudo-skipped")
            .or_insert(0) += tree.generated_pseudo_skips;
    }
    let mut list: Vec<Command> = Vec::new();
    let root = tree.roots[0];
    // Canvas background from root (or body) as in the exact painter.
    let canvas = tree.canvas_background();
    if let Some(color) = canvas {
        list.push(Command::Fill {
            rect: Rect {
                x: 0,
                y: 0,
                width: viewport_width,
                height: viewport_height,
            },
            color: rgb(color),
            source: Source {
                node: tree.boxes[root].source,
                action: None,
                text_range: None,
            },
        });
        painter.stats.fills += 1;
    }
    // Walk top-level blocks: root's descendants in order, block by block.
    let mut cursor = 0i64;
    let root_width = viewport_width;
    let start: Vec<usize> = match tree.boxes[root].kind {
        BoxKind::Block | BoxKind::AnonymousBlock | BoxKind::ListItem => vec![root],
        _ => vec![],
    };
    for top_index in start {
        cursor += painter.layout_block(top_index, 0, cursor, root_width, &mut list, (0, 0));
    }
    for _ in 0..painter.measure_depth_skips.len() {
        painter.stats.approx("flex-row-measure-depth-skipped");
    }
    Ok((list, painter.stats, cursor))
}

/// Restricted CSS 2.2 §10.3.3 via the engine resolver, plus the one
/// extension it refuses: a `max-width` cap, applied by re-running with
/// the cap as the used width so auto margins split the leftover
/// (`.mw7.center` and friends). Returns the geometry and whether the
/// cap fired. LTR only, matching the resolver's own restriction.
fn capped_block_width(
    width: crate::computed_style::Length,
    max_width: crate::computed_style::Length,
    containing: u32,
    left_edge: u32,
    right_edge: u32,
    margin_left: Option<i64>,
    margin_right: Option<i64>,
) -> (crate::box_tree::UsedBlockWidth, bool) {
    let geom = crate::box_tree::used_block_width_edges(
        width,
        containing,
        left_edge,
        right_edge,
        margin_left,
        margin_right,
        false,
    );
    if let crate::computed_style::Length::Px(cap) = max_width {
        if geom.content > cap {
            return (
                crate::box_tree::used_block_width_edges(
                    crate::computed_style::Length::Px(cap),
                    containing,
                    left_edge,
                    right_edge,
                    margin_left,
                    margin_right,
                    false,
                ),
                true,
            );
        }
    }
    (geom, false)
}

#[cfg(test)]
#[test]
fn basic_breaker_collapses_inter_word_space() {
    let lines = crate::basic_text::place(&[("four five six", false)], 100, false, |ch, _| {
        Some(if ch == ' ' { 5 } else { 10 })
    })
    .unwrap();
    assert_eq!(lines.glyphs[5].character, 'f');
    assert_eq!(lines.glyphs[5].x, 45);
}

#[cfg(test)]
mod hgeom_tests {
    use super::capped_block_width;
    use crate::computed_style::Length;

    #[test]
    fn auto_margins_split_free_space() {
        // 700px block in an 800px container, both margins auto.
        let (geom, capped) =
            capped_block_width(Length::Px(700), Length::Auto, 800, 0, 0, None, None);
        assert!(!capped);
        assert_eq!(geom.content, 700);
        assert_eq!(geom.margin_left, 50);
        assert_eq!(geom.margin_right, 50);
    }

    #[test]
    fn max_width_cap_recenters() {
        // width:auto fills 800, capped to 768: the re-run splits the
        // 32px leftover across the two auto margins.
        let (geom, capped) =
            capped_block_width(Length::Auto, Length::Px(768), 800, 0, 0, None, None);
        assert!(capped);
        assert_eq!(geom.content, 768);
        assert_eq!(geom.margin_left, 16);
        assert_eq!(geom.margin_right, 16);
    }

    #[test]
    fn cap_below_content_does_not_fire_and_one_sided_auto_absorbs() {
        let (geom, capped) =
            capped_block_width(Length::Px(500), Length::Px(768), 800, 0, 0, Some(10), None);
        assert!(!capped);
        assert_eq!(geom.margin_left, 10);
        assert_eq!(geom.margin_right, 290);
    }

    #[test]
    fn over_wide_content_overruns_the_right_margin() {
        // CSS 2.2 §10.3.3 over-constrained LTR: the right margin absorbs
        // the overflow (goes negative); content keeps its used width.
        let (geom, _) = capped_block_width(Length::Px(900), Length::Auto, 800, 0, 0, None, None);
        assert_eq!(geom.content, 900);
        assert_eq!(geom.margin_left, 0);
        assert_eq!(geom.margin_right, -100);
    }
}

#[cfg(test)]
mod media_eval_tests {
    use super::*;
    use crate::style_syntax::MediaFit;

    /// The engine's verdict, the same call the prefilter now makes.
    fn verdict(p: &str, width: u32) -> Option<bool> {
        let rest = p.trim_start().get(6..).filter(|_| {
            p.trim_start()
                .get(..6)
                .is_some_and(|h| h.eq_ignore_ascii_case("@media"))
        })?;
        match crate::media_query::evaluate(rest, crate::media_query::MediaContext::new(width)) {
            MediaFit::Screen => Some(true),
            MediaFit::Skip => Some(false),
            MediaFit::Unknown => None,
        }
    }

    #[test]
    fn media_width_verdicts_at_the_supplied_width() {
        assert_eq!(
            verdict("@media only screen and (max-width: 700px)", 800),
            Some(false)
        );
        assert_eq!(
            verdict("@media only screen and (max-width: 900px)", 800),
            Some(true)
        );
        assert_eq!(
            verdict("@media screen and (min-width: 45em)", 800),
            Some(true)
        ); // 720px
        assert_eq!(
            verdict("@media screen and (min-width: 60em)", 800),
            Some(false)
        );
        assert_eq!(
            verdict("@media (min-width: 700px) and (max-width: 900px)", 800),
            Some(true)
        );
        assert_eq!(verdict("@media print", 800), Some(false));
        assert_eq!(verdict("@media screen", 800), Some(true));
        // undecidable stays undecidable: the block is kept, the engine refuses it in one place
        assert_eq!(verdict("@media print, (max-width: 900px)", 800), None);
        assert_eq!(verdict("@media (hover: hover)", 800), None);
        assert_eq!(
            verdict("@media not screen and (max-width: 700px)", 800),
            None
        );
        assert_eq!(verdict("@media (400px <= width <= 900px)", 800), None);
        assert_eq!(
            verdict("@media screen and (orientation: landscape)", 800),
            None
        );
        assert_eq!(verdict("@media (prefers-color-scheme: dark)", 800), None);
    }

    /// The defect this replaced: the prefilter decided every width condition at a hardcoded 800
    /// while layout ran at 489, so a narrow-only block was dropped on the device it was written
    /// for. The same prelude must answer differently at the two widths.
    #[test]
    fn a_narrow_only_block_survives_at_the_width_it_targets() {
        let p = "@media screen and (max-width: calc(639px))";
        assert_eq!(verdict(p, 489), Some(true));
        assert_eq!(verdict(p, 800), Some(false));

        let html = b"<div class=\"a\"></div>";
        let css = b"@media screen and (max-width: calc(639px)) { .a { display: none; } }";
        let (narrow, stats) = prefilter_linked_sheet_for_basic(html, css, 489);
        assert!(
            String::from_utf8_lossy(&narrow).contains("display: none"),
            "narrow block must survive at 489: {}",
            String::from_utf8_lossy(&narrow)
        );
        assert_eq!(stats.media_blocks_dropped, 0);
        let (wide, stats) = prefilter_linked_sheet_for_basic(html, css, 800);
        assert!(
            !String::from_utf8_lossy(&wide).contains("display: none"),
            "narrow block must be dropped at 800: {}",
            String::from_utf8_lossy(&wide)
        );
        assert_eq!(stats.media_blocks_dropped, 1);
    }

    #[test]
    fn media_prefilter_drops_false_blocks_and_keeps_true_ones() {
        let census = census_of(b"<div class=\"a b\"></div>");
        let css = b"@media only screen and (max-width: 700px) { .a { color: red; } }\n@media (max-width: 900px) { .b { color: blue; } }\n@media (hover: hover) { .a { color: green; } }";
        let (out, kept, _dropped, _off, _vh, media_dropped) = prefilter_css(css, &census, 800);
        let text = String::from_utf8(out).unwrap();
        assert!(!text.contains("color: red"), "false block must go: {text}");
        assert!(text.contains("color: blue"), "true block stays: {text}");
        assert!(
            text.contains("color: green"),
            "undecidable block stays: {text}"
        );
        assert_eq!(media_dropped, 1);
        assert!(kept >= 2);
    }
}

#[cfg(test)]
#[test]
fn selected_option_boolean_presence_is_quote_aware() {
    for attr in [
        "selected",
        "selected=selected",
        "selected=''",
        "selected=\"\"",
        "SeLeCtEd = 'false'",
    ] {
        let html = format!("<option>Small</option><option value='large' {attr}>Large</option>");
        assert_eq!(
            selected_option_text(html.as_bytes()),
            Some(b"Large".to_vec()),
            "{attr}"
        );
    }
    for attr in [
        "data-selected",
        "selectedness",
        "title=' selected'",
        "title=\" selected=1\"",
        "value='x selected y'",
    ] {
        let html = format!("<option {attr}>Small</option><option selected>Large</option>");
        assert_eq!(
            selected_option_text(html.as_bytes()),
            Some(b"Large".to_vec()),
            "{attr}"
        );
    }
    assert_eq!(
        selected_option_text(b"<option>Small</option><option>Large</option>"),
        Some(b"Small".to_vec())
    );
}

#[cfg(test)]
#[test]
fn normalized_select_uses_boolean_selected_not_first_option() {
    let ((normalized,_),_,_)=normalize_for_basic_full(b"<label>Size</label><select><option>Small</option><option selected>Large</option></select>", 800);
    let text = String::from_utf8(normalized).unwrap();
    assert!(text.contains("Large"), "{text}");
    assert!(!text.contains("Small"), "{text}");
}

#[cfg(test)]
mod partial_stats_tests {
    use super::PartialStats;

    /// A render with nothing skipped and nothing cut is complete.
    #[test]
    fn an_untouched_render_is_complete() {
        assert!(PartialStats::default().complete());
    }

    /// Truncating the intake tree drops blocks before the paint loop runs, so
    /// nothing is recorded in `skips`. `complete()` must still refuse to call
    /// the render complete, or a page that lost half its stylesheet reports
    /// itself whole.
    #[test]
    fn intake_truncation_makes_a_render_incomplete() {
        let stats = PartialStats {
            intake_truncated: true,
            ..PartialStats::default()
        };
        assert!(stats.skips.is_empty(), "the fixture must not skip anything");
        assert!(
            !stats.complete(),
            "an intake-truncated render is partial by construction"
        );
    }

    /// Output truncation keeps its own refusal, unchanged by the intake fix.
    #[test]
    fn output_truncation_makes_a_render_incomplete() {
        let stats = PartialStats {
            output_truncated: true,
            ..PartialStats::default()
        };
        assert!(!stats.complete());
    }

    /// A skipped kind still refuses, unchanged by the intake fix.
    #[test]
    fn a_skipped_kind_makes_a_render_incomplete() {
        let mut stats = PartialStats::default();
        stats.skips.insert("shadow", 1);
        assert!(!stats.complete());
    }
}

#[test]
fn form_previews_show_choice_state_without_exposing_values() {
    let ((normalized, _), _, _) = normalize_for_basic_full(
        br#"<label><input type=radio name=size value=small>Small</label>
        <INPUT TYPE = 'RADIO' checked value=large>Large
        <input type="checkbox" title=" checked">First
        <input type=checkbox checked>Second
        <input type=password value="private">
        <input type=hidden value="secret">"#,
        320,
    );
    let text = String::from_utf8(normalized).unwrap();
    for expected in [
        "( ) Small",
        "(*) Large",
        "[ ] First",
        "[x] Second",
        "Password",
    ] {
        assert!(text.contains(expected), "{text}");
    }
    for hidden in ["private", "secret", "small", "large"] {
        assert!(!text.contains(hidden), "{text}");
    }
}
