//! The inner columns of a multicol box that itself continues into another
//! column. Complete rows fill their fragment, only the last one balances.

use super::{Display, Flow, Id, Mode, Run};

#[derive(Clone, Copy)]
pub(super) struct Room {
    pub height: f32,
    pub stride: f32,
    /// Block continuations already carry their own slices. Keep their
    /// offsets in outer-column coordinates rather than moving them twice.
    pub block_step: Option<f32>,
}

impl Flow {
    /// With one divisible inner set whose height is known, the balance
    /// point can be found before layout. The outer box's height limits
    /// each fragment, but does not force it to fill all that space.
    fn balanced_outer_height(&self, id: Id, run: &Run) -> Option<f32> {
        let parent = self.node(run.owner);
        let outer = &parent.look;
        let (Some(count), None) = outer.columns? else {
            return None;
        };
        let inner = &self.node(id).look;
        if run.mode.vertical
            || inner.unbroken
            || inner.ignores_contents[1]
            || inner.column_span_all
            || !crate::block::shows_all(inner.overflow)
            || !inner.min[1].is_auto()
            || !inner.max[1].is_auto()
            || !matches!(inner.display, Display::Block | Display::FlowRoot)
            || parent
                .rare
                .as_ref()
                .is_some_and(|r| r.outer_columns.is_some())
        {
            return None;
        }
        let mut kids =
            parent.kids.iter().copied().filter(|&k| {
                !matches!(self.node(k).kind, crate::Kind::Text(_)) || !self.is_blank(k)
            });
        if kids.next() != Some(id) || kids.next().is_some() {
            return None;
        }
        let edges = self.edges(id, Some(run.line));
        if edges.inner_along(1) != 0.0 || edges.margin[0] != 0.0 || edges.margin[2] != 0.0 {
            return None;
        }
        let cap = outer
            .column_height
            .or(run.base)
            .or_else(|| self.len(outer.max[1], None));
        let total = match self.named_own(id, 1, run.base, &edges) {
            Some(height) => height,
            None if inner.size[1].is_auto() => self.divisible_columns(id, cap)?,
            None => return None,
        };
        let average = total / f32::from(count.clamp(1, 1000));
        Some(cap.map_or(average, |h| average.min(h)))
    }

    /// An auto-height set of divisible blocks can use all the columns
    /// inside each outer column, including with sequential fill. Only
    /// count blocks whose full contribution is known before layout.
    fn divisible_columns(&self, id: Id, cap: Option<f32>) -> Option<f32> {
        use crate::{Kind, Len};
        let node = self.node(id);
        let (Some(count), None) = node.look.columns? else {
            return None;
        };
        if count < 2 || node.look.column_height.is_some() || node.look.column_wrap == Some(true) {
            return None;
        }
        let mut total = 0.0;
        for &k in node.kids.iter() {
            let child = self.node(k);
            if matches!(child.kind, Kind::Text(_)) && self.is_blank(k) {
                continue;
            }
            let style = &child.look;
            let Len::Px(height) = style.size[1] else {
                return None;
            };
            if !matches!(child.kind, Kind::Box | Kind::Anonymous)
                || !matches!(style.display, Display::Block | Display::FlowRoot)
                || !child.kids.is_empty()
                || style.mode != node.look.mode
                || style.floats()
                || style.is_out()
                || style.ignores_contents[1]
                || style.column_span_all
                || style.column_breaks != [false; 2]
                || style.columns.is_some()
                || style.resize.is_some()
                || !style.min[1].is_auto()
                || !style.max[1].is_auto()
                || !crate::block::shows_all(style.overflow)
                || (style.unbroken && cap.is_none_or(|h| height <= h))
                || [0, 2].iter().any(|&side| {
                    style.margin[side] != Len::ZERO
                        || style.border[side] != 0.0
                        || style.padding[side] != Len::ZERO
                })
            {
                return None;
            }
            total += height.max(0.);
        }
        Some(total / f32::from(count.min(1000)))
    }

    /// A preceding block changes the space available in the first
    /// column without changing the size requested of this box. Include
    /// that space and the outer column step when deciding whether to reuse
    /// layout. The inner box can be narrower than the column it sits in.
    pub(crate) fn set_outer_columns(&mut self, id: Id, run: &Run, y: f32) {
        let outer = &self.node(run.owner).look;
        let height = if outer.fills {
            outer.column_height.or(run.base)
        } else if y == 0.0 {
            self.balanced_outer_height(id, run)
        } else {
            None
        };
        let here = height
            .filter(|&h| {
                h > 0.0
                    && outer.columns.is_some()
                    && !outer.column_wrap.unwrap_or(outer.column_height.is_some())
                    && self.node(id).look.mode == run.mode
            })
            .map(|height| [height, y.max(0.0) % height, run.column_step]);
        // A positioned wrapper is laid out again once its containing
        // block has been split. Its inner columns now have the height
        // and stride of the outer set, even across that wrapper.
        let here = here.or_else(|| {
            if !outer.is_out()
                || outer.columns.is_some()
                || run.mode.vertical
                || self.node(id).look.mode != run.mode
            {
                return None;
            }
            let slice = self.slice(run.owner)?;
            let [step, high] = slice.continuation?;
            let used = slice.start - slice.breaks[slice.first()][0];
            (high > 0.0 && slice.mode == run.mode).then(|| [high, (used + y).max(0.0) % high, step])
        });
        let node = self.node_mut(id);
        if node.rare.as_ref().and_then(|r| r.outer_columns) != here {
            node.forget();
            node.rare().outer_columns = here;
        }
    }

    /// Reserve repeated decorations before collecting margins and break
    /// positions. Ordinary following blocks can move as a unit. A float,
    /// line or another multicol would need layout again at its new offset.
    pub(super) fn reserve_clones(&mut self, run: &mut Run, before: usize, height: f32) -> f32 {
        let block = run.mode.block();
        for (i, &id) in run.placed.iter().enumerate().skip(before).rev() {
            let node = self.node(id);
            if self.is_in_lines(id) && node.place.fragments.is_empty() {
                continue;
            }
            if node.look.floats() || node.look.is_out() || self.is_inline(id) {
                break;
            }
            if node.look.columns.is_none() {
                continue;
            }
            if !node.look.clones
                || !self.is_divided(id, run, Some(height))
                || node.look.size[block].is_auto()
                || node.kids.iter().any(|&k| !self.is_inline(k))
            {
                break;
            }
            let decoration = run.mode.sides(node.place.border).across()
                + run.mode.sides(node.place.padding).across();
            let room = height - decoration;
            if decoration <= 0.0 || room <= 0.0 {
                break;
            }
            let end = node.place.at[1] + node.place.size[block];
            let content = node.place.size[block] - decoration;
            let extra = ((content / room).ceil() - 1.0).clamp(0.0, 999.0) * decoration;
            self.node_mut(id).place.size[block] += extra;
            for &next in &run.placed[i + 1..] {
                // Direct children still have logical (inline, block) offsets.
                if !self.is_in_lines(next) {
                    self.node_mut(next).place.at[1] += extra;
                }
            }
            if let Some(last) = run.last.as_mut().filter(|y| **y >= end) {
                *last += extra;
            }
            return extra;
        }
        0.0
    }

    /// A positioned block is laid out after the outer columns. Its
    /// contents must follow their own breaks, including a monolithic
    /// first child that extends beyond the room left by the holder.
    pub(super) fn positioned_blocks(&mut self, id: Id) {
        let Some(area) = self.slice(id) else { return };
        let Some([step, height]) = area.continuation else {
            return;
        };
        let node = self.node(id);
        if area.mode != Mode::default()
            || height <= 0.0
            || node.kids.is_empty()
            || !matches!(node.look.display, Display::Block | Display::FlowRoot)
            || node.look.columns.is_some()
            || !node.look.size[1].is_auto()
            || node.place.size[1] <= height
            || area.breaks.len() <= 1
        {
            return;
        }
        // Only a contiguous stack of blocks. A complex formatting
        // context has its own fragmentation and must keep its offsets.
        let mut blocks = Vec::new();
        let mut end = 0.;
        for &k in node.kids.iter() {
            let child = self.node(k);
            if self.is_in_lines(k) && child.place.fragments.is_empty() {
                continue;
            }
            let p = &child.place;
            if child.look.is_out()
                || child.look.floats()
                || p.holder != id
                || !matches!(child.look.display, Display::Block | Display::FlowRoot)
                || child.look.mode != area.mode
                || (p.at[1] - end).abs() > 0.01
                || p.size[1] <= 0.0
                || p.moved != [0.; 2]
            {
                return;
            }
            blocks.push(k);
            end += p.size[1];
        }
        if blocks.is_empty() || (end - node.place.size[1]).abs() > 0.01 {
            return;
        }
        let mut slice = area.clone();
        if let [k] = blocks[..] {
            // A single divisible box filling the positioned block shares
            // its entire map, including continuations before the holder.
            let child = self.node(k);
            if child.kids.is_empty() && !child.look.ignores_contents[1] && !child.look.unbroken {
                let child = self.node_mut(k);
                child.rare().column_slice = Some(slice);
                child.done = None;
                self.node_mut(id).done = None;
            }
            return;
        }
        if blocks
            .iter()
            .any(|&k| !self.node(k).look.ignores_contents[1])
        {
            return;
        }
        let first = slice.first();
        let [mut top, x, y] = slice.breaks[first];
        let mut breaks = slice.breaks[..=first].to_vec();
        for k in blocks {
            let child = self.node_mut(k);
            let at = slice.start + child.place.at[1];
            let end = at + child.place.size[1];
            // Always make progress, even if the first block is taller
            // than the remaining column or a whole fresh one.
            if at > slice.start + 0.01 && end > top + height + 0.01 && breaks.len() < 1000 {
                top = at;
                let dx = (breaks.len() - first) as f32 * step;
                breaks.push([top, x + dx, y + breaks[first][0] - top]);
            }
            let [_, dx, dy] = breaks[breaks.len() - 1];
            child.place.at[0] += dx - x;
            child.place.at[1] += dy - y;
        }
        slice.breaks = breaks.into();
        let node = self.node_mut(id);
        node.rare().column_slice = Some(slice);
        node.done = None;
    }

    /// Block children already placed across several inner columns are
    /// measured in outer-column coordinates. Splitting them again can
    /// push the whole set past a tall child in a later column.
    pub(super) fn placed_inner_blocks(&self, id: Id) -> bool {
        let node = self.node(id);
        if node.rare.as_ref().is_some_and(|r| r.is_in_outer) {
            return true;
        }
        node.look.columns.is_some()
            && node.look.size[1].is_auto()
            && !node.look.mode.vertical
            && node
                .rare
                .as_ref()
                .is_some_and(|r| r.outer_columns.is_some() && !r.between.is_empty())
            // A spanner splits the inner flow into independent sets.
            // Its own fragments still belong to the outer columns.
            && !node.kids.iter().any(|&k| self.node(k).look.column_span_all)
            && node
                .kids
                .iter()
                .any(|&child| self.column_owner(child) == Some(id))
    }

    /// The columns around those that are laid out just now, where rows of these
    /// or what goes over them have to heed them.
    pub(super) fn outer_of(&self, run: &Run) -> Option<super::sets::Outer> {
        let node = self.node(run.owner);
        let [high, used, step] = node.rare.as_ref()?.outer_columns?;
        let edge = |e: [f32; 4]| run.mode.sides(e);
        let (border, padding) = (edge(node.place.border), edge(node.place.padding));
        let first = high - used - border.before - padding.before;
        let is_fine = !run.mode.vertical && !node.look.clones && high > 1.0;
        is_fine.then_some(super::sets::Outer {
            first: if first > 1.0 { first } else { first + high },
            high,
            step,
        })
    }

    /// A definite outer column can be used while laying out a taller
    /// inner one. Explicit row layout already has its own constraint.
    pub(super) fn nested_room(&self, run: &Run, lines: bool, count: usize) -> Option<Room> {
        let node = self.node(run.owner);
        let [stride, used, step] = node.rare.as_ref()?.outer_columns?;
        let inner = &node.look;
        if inner.column_height.is_some() || inner.column_wrap == Some(true) {
            return None;
        }
        let border = run.mode.sides(node.place.border);
        let padding = run.mode.sides(node.place.padding);
        // An auto-height paragraph can continue across rows too. Its bottom
        // decoration follows the final balanced row, not every outer break.
        if lines && run.base.is_none() {
            return (used == 0.0
                && !run.mode.vertical
                && !inner.fills
                && !inner.clones
                && inner.max[1].is_auto()
                && border.before + padding.before == 0.0
                && run.next_y() > stride * count as f32)
                .then_some(Room {
                    height: stride,
                    stride,
                    block_step: None,
                });
        }
        let decoration = border.across() + padding.across();
        if decoration != 0.0 && !inner.clones {
            return None;
        }
        let mut height = stride - decoration;
        let block_step = if lines {
            if run.base? <= height {
                return None;
            }
            None
        } else {
            if run.base.is_some() || run.mode.vertical {
                return None;
            }
            height -= used;
            // A spanning child interrupts the inner column set. The
            // surrounding flow must still see its containing block.
            if run.placed.iter().any(|&id| {
                self.node(id)
                    .kids
                    .iter()
                    .any(|&k| self.node(k).look.column_span_all)
            }) {
                return None;
            }
            // If a child fits intact in a fresh outer column, let the
            // outer flow move it there. Avoiding the break before this
            // set takes precedence over keeping its first child whole.
            if used > 0.0
                && !inner.avoid_column_before
                && run.placed.iter().any(|&id| {
                    let child = self.node(id);
                    let size = child.place.size[run.mode.block()];
                    child.look.unbroken && !child.look.is_out() && size > height && size <= stride
                })
            {
                return None;
            }
            Some(step)
        };
        (height > 0.0).then_some(Room {
            height,
            stride,
            block_step,
        })
    }
}

/// Complete columns keep their original line breaks. In the last row,
/// distribute the remaining lines among the available columns. Varying
/// line heights and forced breaks retain the breaks chosen by layout.
pub(super) fn balance_tail(starts: &mut Vec<f32>, n: usize, lines: &[[f32; 2]]) {
    let first = (starts.len() - 1) / n * n;
    let top = starts[first];
    let tail = &lines[lines.partition_point(|line| line[0] < top - 0.01)..];
    let Some(&[a, b]) = tail.first() else { return };
    let step = b - a;
    if step <= 0.0
        || (top - a).abs() > 0.01
        || !tail.iter().enumerate().all(|(i, &[lo, hi])| {
            (lo - top - step * i as f32).abs() < 0.01 && (hi - lo - step).abs() < 0.01
        })
    {
        return;
    }
    starts.truncate(first);
    starts.extend(
        tail.iter()
            .step_by(tail.len().div_ceil(n))
            .map(|line| line[0]),
    );
}

#[cfg(test)]
mod tests {
    use super::balance_tail;
    use crate::style::Display;
    use crate::{Average, Flow, Id, Kind, Len, Look, Style};
    use std::rc::Rc;

    fn add(f: &mut Flow, parent: Id, style: Style) -> Id {
        let id = f.add(Kind::Box, Look::new(style));
        let mut kids = f.kids(parent).to_vec();
        kids.push(id);
        f.set_kids(parent, kids);
        id
    }

    fn block(height: Len) -> Style {
        Style {
            display: Display::Block,
            size: [Len::Auto, height],
            ..Style::default()
        }
    }

    fn outer(gap: f32) -> (Flow, Id) {
        let mut f = Flow::new(Rc::new(Average));
        f.set_view([300., 300.]);
        let root = f.add(
            Kind::Box,
            Look::new(Style {
                columns: Some((Some(2), None)),
                gap: [Len::Px(gap); 2],
                fills: true,
                size: [Len::Px(100.); 2],
                display: Display::Block,
                ..Style::default()
            }),
        );
        f.set_root(Some(root));
        (f, root)
    }

    #[test]
    fn nested_columns_balance_at_the_outer_breaks_and_keep_their_own_rules() {
        let (mut f, root) = outer(0.);
        let mut style = f.node(root).look.style.clone();
        style.fills = false;
        f.set_look(root, Look::new(style));
        let inner = add(
            &mut f,
            root,
            Style {
                columns: Some((Some(2), None)),
                gap: [Len::ZERO; 2],
                ..block(Len::Px(160.))
            },
        );
        let child = add(&mut f, inner, block(Len::Px(320.)));
        f.lay_out();
        assert_eq!(f.column_pieces(inner), [[0., 0., 80.], [50., 0., 80.]]);
        assert_eq!(
            f.column_pieces(child),
            [
                [0., 0., 80.],
                [25., 0., 80.],
                [50., 0., 80.],
                [75., 0., 80.]
            ]
        );
        assert_eq!(f.between_columns(inner), [[25., 0., 80.], [25., 80., 80.]]);
        assert_eq!(f.between_columns(root), [[50., 0., 100.]]);
    }

    #[test]
    fn a_balanced_outer_set_uses_all_the_columns_of_an_auto_height_inner_set() {
        for (fills, unbroken, height) in [(true, false, Len::Auto), (false, true, Len::Px(100.))] {
            let (mut f, root) = outer(0.);
            let mut style = f.node(root).look.style.clone();
            style.fills = false;
            style.size[1] = height;
            f.set_look(root, Look::new(style));
            let inner = add(
                &mut f,
                root,
                Style {
                    columns: Some((Some(2), None)),
                    gap: [Len::ZERO; 2],
                    fills,
                    ..block(Len::Auto)
                },
            );
            let child = add(
                &mut f,
                inner,
                Style {
                    unbroken,
                    ..block(Len::Px(400.))
                },
            );
            f.lay_out();
            assert_eq!(f.place(root).size[1], 100.);
            assert_eq!(
                f.column_pieces(child),
                [
                    [0., 0., 100.],
                    [25., 0., 100.],
                    [50., 0., 100.],
                    [75., 0., 100.]
                ]
            );
        }
    }

    #[test]
    fn cloned_edges_advance_following_blocks_before_fragmentation() {
        let (mut f, root) = outer(0.);
        let inner = add(
            &mut f,
            root,
            Style {
                columns: Some((Some(2), None)),
                clones: true,
                border: [10., 0., 10., 0.],
                ..block(Len::Px(160.))
            },
        );
        let next = add(&mut f, root, block(Len::Px(20.)));
        let tail = add(&mut f, root, block(Len::Px(10.)));
        f.lay_out();
        assert_eq!(f.column_pieces(inner), [[0., 0., 100.], [50., 0., 100.]]);
        assert_eq!(f.origin(next), [100., 0.]);
        assert_eq!(f.origin(tail), [100., 20.]);
    }

    #[test]
    fn a_preceding_block_changes_the_available_column_height() {
        let (mut f, root) = outer(0.);
        let before = add(&mut f, root, block(Len::Px(70.)));
        let inner = add(
            &mut f,
            root,
            Style {
                columns: Some((Some(4), None)),
                gap: [Len::ZERO; 2],
                fills: true,
                ..block(Len::Auto)
            },
        );
        let child = add(&mut f, inner, block(Len::Px(60.)));
        for (used, count) in [(70., 2), (40., 0), (80., 3), (70., 2)] {
            f.set_look(before, Look::new(block(Len::Px(used))));
            f.lay_out();
            assert_eq!(f.origin(inner), [0., used]);
            assert_eq!(f.place(inner).size[1], 100. - used);
            assert_eq!(f.column_pieces(child).len(), count);
        }
    }

    #[test]
    fn moving_to_flex_discards_the_old_outer_column_height() {
        let (mut f, root) = outer(0.);
        let before = add(&mut f, root, block(Len::Px(70.)));
        let inner = add(
            &mut f,
            root,
            Style {
                columns: Some((Some(2), None)),
                gap: [Len::ZERO; 2],
                fills: true,
                size: [Len::Px(50.), Len::Auto],
                ..block(Len::Auto)
            },
        );
        let child = add(&mut f, inner, block(Len::Px(60.)));
        f.lay_out();
        assert_eq!(f.place(inner).size[1], 30.);
        assert_eq!(f.column_pieces(child).len(), 2);

        let flex = || {
            Look::new(Style {
                display: Display::Flex,
                size: [Len::Px(50.), Len::Auto],
                tracks: Some(Rc::new(crate::style::Tracks::default())),
                ..Style::default()
            })
        };
        f.set_kids(root, vec![before]);
        let new = f.add(Kind::Box, flex());
        f.set_kids(new, vec![inner]);
        f.set_root(Some(new));
        f.lay_out();
        assert_eq!(f.place(inner).size[1], 60.);
        assert!(f.column_pieces(child).is_empty());

        f.set_kids(new, Vec::new());
        f.set_kids(root, vec![before, inner]);
        f.set_root(Some(root));
        f.lay_out();
        assert_eq!(f.place(inner).size[1], 30.);
        // A change in display can leave the same node as parent.
        f.set_kids(root, vec![inner]);
        f.set_look(root, flex());
        f.lay_out();
        assert_eq!(f.place(inner).size[1], 60.);
        assert!(f.column_pieces(child).is_empty());
    }

    #[test]
    fn an_intact_child_can_wait_for_a_full_column_unless_its_parent_stays() {
        let (mut f, root) = outer(0.);
        add(&mut f, root, block(Len::Px(50.)));
        let style = |avoid_column_before| Style {
            columns: Some((Some(2), None)),
            gap: [Len::ZERO; 2],
            fills: true,
            avoid_column_before,
            ..block(Len::Auto)
        };
        let inner = add(&mut f, root, style(false));
        let child = add(
            &mut f,
            inner,
            Style {
                unbroken: true,
                ..block(Len::Px(100.))
            },
        );
        f.lay_out();
        assert_eq!(f.origin(child), [50., 0.]);
        assert!(f.column_pieces(child).is_empty());
        f.set_look(inner, Look::new(style(true)));
        f.lay_out();
        assert_eq!(f.origin(child), [0., 50.]);
        assert_eq!(f.column_pieces(child), [[0., 0., 50.], [25., 0., 50.]]);
    }

    #[test]
    fn narrow_columns_carry_their_positioned_children_by_the_outer_step() {
        use crate::style::Position;
        let (mut f, root) = outer(20.);
        let inner = add(
            &mut f,
            root,
            Style {
                columns: Some((Some(2), None)),
                fills: true,
                size: [Len::Px(30.), Len::Auto],
                gap: [Len::ZERO; 2],
                ..block(Len::Auto)
            },
        );
        add(&mut f, inner, block(Len::Px(200.)));
        let holder = add(
            &mut f,
            inner,
            Style {
                position: Position::Relative,
                ..block(Len::Px(200.))
            },
        );
        let child = add(
            &mut f,
            holder,
            Style {
                position: Position::Absolute,
                inset: [Len::ZERO, Len::Auto, Len::Auto, Len::ZERO],
                ..block(Len::Px(200.))
            },
        );
        // Changing only the outer width should move the second row, even
        // though the inner columns still have exactly the same width.
        for (width, step) in [(100., 60.), (160., 90.), (100., 60.)] {
            let mut style = f.node(root).look.style.clone();
            style.size[0] = Len::Px(width);
            f.set_look(root, Look::new(style));
            f.lay_out();
            assert_eq!(f.origin(child), [step, 0.]);
            assert_eq!(f.column_pieces(child), [[0., 0., 100.], [15., 0., 100.]]);
        }
    }

    #[test]
    fn wrapped_inner_rows_follow_the_resolved_outer_percentage_gap() {
        let (mut f, root) = outer(0.);
        let mut style = f.node(root).look.style.clone();
        style.gap[1] = Len::Part(0.2);
        f.set_look(root, Look::new(style));
        let inner = add(
            &mut f,
            root,
            Style {
                columns: Some((Some(2), None)),
                column_height: Some(60.),
                fills: true,
                gap: [Len::ZERO; 2],
                size: [Len::Px(30.), Len::Auto],
                ..block(Len::Auto)
            },
        );
        let child = add(&mut f, inner, block(Len::Px(240.)));
        f.lay_out();
        assert_eq!(
            f.column_pieces(child),
            [
                [0., 0., 60.],
                [15., 0., 60.],
                [60., 0., 60.],
                [75., 0., 60.]
            ]
        );
    }

    #[test]
    fn forced_inner_breaks_resume_in_the_next_outer_column() {
        let (mut f, root) = outer(20.);
        let inner = add(
            &mut f,
            root,
            Style {
                columns: Some((Some(2), None)),
                gap: [Len::Px(20.); 2],
                ..block(Len::Auto)
            },
        );
        let container = add(&mut f, inner, block(Len::Auto));
        for _ in 0..2 {
            add(
                &mut f,
                container,
                Style {
                    column_breaks: [false, true],
                    ..block(Len::Px(10.))
                },
            );
        }
        add(&mut f, container, block(Len::Px(200.)));
        f.lay_out();
        assert_eq!(
            f.column_pieces(container),
            [
                [0., 0., 100.],
                [30., 0., 100.],
                [60., 0., 100.],
                [90., 0., 100.]
            ]
        );
        assert_eq!(
            f.between_columns(inner),
            [[20., 0., 100.], [20., 100., 100.]]
        );
    }

    #[test]
    fn later_inner_blocks_start_at_the_top_of_a_full_outer_column() {
        let (mut f, root) = outer(0.);
        add(&mut f, root, block(Len::Px(50.)));
        let inner = add(
            &mut f,
            root,
            Style {
                columns: Some((Some(2), None)),
                fills: true,
                gap: [Len::ZERO; 2],
                ..block(Len::Auto)
            },
        );
        let first = add(&mut f, inner, block(Len::Px(100.)));
        let second = add(&mut f, inner, block(Len::Px(50.)));
        let tall = add(
            &mut f,
            inner,
            Style {
                ignores_contents: [true; 2],
                ..block(Len::Px(150.))
            },
        );
        f.lay_out();
        assert_eq!(f.column_pieces(first), [[0., 0., 50.], [25., 0., 50.]]);
        assert_eq!(f.origin(second), [50., 0.]);
        assert_eq!(f.origin(tall), [75., 0.]);
        assert_eq!(f.column_pieces(inner), [[0., 0., 50.], [50., -50., 100.]]);
    }

    #[test]
    fn positioned_stack_breaks_between_monolithic_children() {
        use crate::style::Position;
        let (mut f, root) = outer(0.);
        add(&mut f, root, block(Len::Px(70.)));
        let holder = add(
            &mut f,
            root,
            Style {
                holds_fixed: true,
                position: Position::Relative,
                ..block(Len::Px(30.))
            },
        );
        let positioned = add(
            &mut f,
            holder,
            Style {
                position: Position::Absolute,
                size: [Len::Px(50.), Len::Auto],
                ..block(Len::Auto)
            },
        );
        let child = |height| Style {
            ignores_contents: [true; 2],
            ..block(Len::Px(height))
        };
        let first = add(&mut f, positioned, child(50.));
        let second = add(&mut f, positioned, child(100.));
        f.lay_out();
        assert_eq!(f.origin(first), [0., 70.]);
        assert_eq!(
            f.column_ancestor_piece(holder, second, 0),
            Some([50., -70., 0.])
        );
        assert!(f.column_pieces(second).is_empty());
        assert_eq!(f.origin(second), [50., 0.]);
        assert_eq!(
            f.column_pieces(positioned),
            [[0., 0., 50.], [50., -70., 100.]]
        );
    }

    #[test]
    fn a_bottom_border_follows_the_final_balanced_lines() {
        let (mut f, root) = outer(0.);
        let inner = add(
            &mut f,
            root,
            Style {
                columns: Some((Some(2), None)),
                gap: [Len::ZERO; 2],
                border: [0., 0., 20., 0.],
                line_height: Some(20.),
                ..block(Len::Auto)
            },
        );
        let inline = Look::new(Style {
            line_height: Some(20.),
            ..Style::default()
        });
        let mut lines = Vec::new();
        for i in 0..17 {
            if i != 0 {
                lines.push(f.add(Kind::Break, inline.clone()));
            }
            lines.push(f.add(Kind::Text("x".into()), inline.clone()));
        }
        f.set_kids(inner, lines);
        f.lay_out();
        // Five lines in each column first, then four and three. The
        // border fills the last twenty pixels of the second fragment.
        assert_eq!(
            f.between_columns(inner),
            [[25., 0., 100.], [25., 100., 80.]]
        );
        assert_eq!(f.column_pieces(inner), [[0., 0., 100.], [50., 0., 100.]]);
    }

    #[test]
    fn only_the_final_row_balances() {
        let lines: Vec<_> = (0..17).map(|i| [i as f32, (i + 1) as f32]).collect();
        let mut starts = vec![0., 5., 10., 15.];
        balance_tail(&mut starts, 2, &lines);
        assert_eq!(starts, [0., 5., 10., 14.]);
    }
}
