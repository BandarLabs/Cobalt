//! The inner columns of a multicol box that itself continues into another
//! column. Complete rows fill their fragment, only the last one balances.

use super::{Flow, Id, Run};

#[derive(Clone, Copy)]
pub(super) struct Room {
    pub height: f32,
    pub stride: f32,
    /// Block continuations already carry their own slices. Keep their
    /// offsets in outer-column coordinates rather than moving them twice.
    pub block_step: Option<f32>,
}

impl Flow {
    /// A preceding block changes the space available in the first
    /// column without changing the size requested of this box. Include
    /// that space and the outer gap when deciding whether to reuse layout.
    pub(crate) fn set_outer_columns(&mut self, id: Id, run: &Run, y: f32) {
        let outer = &self.node(run.owner).look;
        let height = outer.column_height.or(run.base);
        let here = height
            .filter(|&h| {
                h > 0.0
                    && outer.fills
                    && outer.columns.is_some()
                    && !outer.column_wrap.unwrap_or(outer.column_height.is_some())
                    && self.node(id).look.mode == run.mode
            })
            .map(|height| {
                let gap = self
                    .len(outer.gap[1], None)
                    .unwrap_or(outer.font.size)
                    .max(0.0);
                [height, y.max(0.0) % height, gap]
            });
        let node = self.node_mut(id);
        if node.rare.as_ref().and_then(|r| r.outer_columns) != here {
            node.forget();
            node.rare().outer_columns = here;
        }
    }

    /// Every continuation needs room for its own cloned decorations.
    /// Account for the repeated edges once, after inner layout and
    /// before the outer flow chooses its breaks.
    pub(super) fn reserve_clones(&mut self, id: Id, run: &Run, height: f32) {
        let node = self.node(id);
        if !node.look.clones
            || node.look.columns.is_none()
            || !self.is_divided(id, run, Some(height))
            || node.look.size[run.mode.block()].is_auto()
            || node.kids.iter().any(|&k| !self.is_inline(k))
        {
            return;
        }
        let decoration = run.mode.sides(node.place.border).across()
            + run.mode.sides(node.place.padding).across();
        let room = height - decoration;
        if decoration > 0.0 && room > 0.0 {
            let block = run.mode.block();
            let content = node.place.size[block] - decoration;
            let extra = ((content / room).ceil() - 1.0).clamp(0.0, 999.0);
            self.node_mut(id).place.size[block] += extra * decoration;
        }
    }

    /// A definite outer column can be used while laying out a taller
    /// inner one. Explicit row layout already has its own constraint.
    pub(super) fn nested_room(&self, run: &Run, lines: bool) -> Option<Room> {
        let node = self.node(run.owner);
        let [stride, used, gap] = node.rare.as_ref()?.outer_columns?;
        let inner = &node.look;
        if inner.column_height.is_some() || inner.column_wrap == Some(true) {
            return None;
        }
        let decoration = run.mode.sides(node.place.border).across()
            + run.mode.sides(node.place.padding).across();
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
            Some(run.line + gap)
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
    fn only_the_final_row_balances() {
        let lines: Vec<_> = (0..17).map(|i| [i as f32, (i + 1) as f32]).collect();
        let mut starts = vec![0., 5., 10., 15.];
        balance_tail(&mut starts, 2, &lines);
        assert_eq!(starts, [0., 5., 10., 14.]);
    }
}
