//! Last layout pass for a portrait composition on a wide, short panel.
use super::{
    bar_room_given_up, fills_the_room, layout_flow_node, measure_text_in, typography, wrap_text,
    DisplayMetrics, Face, FontSize, Layout, Node, Rect, Row, Space, Typography, CUT_SHORT,
    MAX_LAYOUT_NODES,
};

pub(super) fn compact(metrics: &DisplayMetrics) -> bool {
    metrics.width > metrics.height && typography() >= Typography::Fine && bar_room_given_up()
}

/// Keep a board beside its controls, or a menu beside its introduction.
/// The screen still owns the same nodes, action ids and page boundaries.
pub(super) fn columns(
    nodes: &[Node],
    area: Rect,
    metrics: &DisplayMetrics,
    layout: &mut Layout,
) -> bool {
    if !compact(metrics) || layout.prose_face == Face::Reading {
        return false;
    }
    let gap = metrics.space(Space::Small);
    let available = area.width - gap;
    let Some((left, right, width)) = split(nodes, area.height, available, metrics) else {
        return false;
    };
    if width <= 0 || width >= available {
        return false;
    }
    // Discard a trial that would lose text or controls in a narrow column.
    let outer = CUT_SHORT.with(|cut| cut.replace(false));
    let mut trial = Layout::default();
    for (column, x, w) in [
        (left, area.x, width),
        (right, area.x + width + gap, available - width),
    ] {
        let mut y = area.y;
        for node in column {
            y = layout_flow_node(
                node,
                x,
                y,
                w,
                area.y + area.height,
                0,
                metrics,
                Face::Text,
                &mut trial,
            );
            trial.flow_height = trial.flow_height.max(y - area.y);
            y += metrics.space(Space::Tight);
        }
    }
    let cut = CUT_SHORT.with(|slot| slot.replace(outer));
    if cut
        || trial.flow_height > area.height
        || trial.nodes.len() + layout.nodes.len() > MAX_LAYOUT_NODES
    {
        return false;
    }
    layout.nodes.extend(trial.nodes);
    layout.context_actions.extend(trial.context_actions);
    layout.text_hits.extend(trial.text_hits);
    layout.flow_height = trial.flow_height;
    true
}

/// Split at a group boundary. Board controls move as a unit, and the
/// status line travels with them so the board has the full panel height.
fn split<'a>(
    nodes: &'a [Node],
    height: i32,
    available: i32,
    metrics: &DisplayMetrics,
) -> Option<(Vec<&'a Node>, Vec<&'a Node>, i32)> {
    match nodes {
        // An already drawn puzzle keeps its portrait cell size until the
        // app paints again. Reserve its full width, including the clue gutter.
        [status @ Node::Secondary { .. }, board @ Node::Board { surface, .. }, tools @ ..]
            if surface.is_valid()
                && !tools.is_empty()
                && tools.iter().all(|n| matches!(n, Node::Band { .. })) =>
        {
            let (left, _) = super::BoardSurface::gutters(
                metrics,
                !surface.row_clues.is_empty(),
                !surface.column_clues.is_empty(),
            );
            let columns = i32::from(surface.columns);
            let width = left
                + columns * metrics.tenth_mm(i32::from(surface.cell_tenth_mm))
                + (columns - 1) * metrics.rule_thickness().max(1);
            let mut right = vec![status];
            right.extend(tools);
            Some((vec![board], right, width))
        }
        [status @ Node::Secondary { .. }, board @ Node::PencilBoard { .. }, keys @ Node::Band { .. }] => {
            Some((vec![board], vec![status, keys], height))
        }
        [status @ Node::Secondary { .. }, board @ Node::Band { .. }, rest @ ..]
            if fills_the_room(board) =>
        {
            let mut right = vec![status];
            let mut columns = 0;
            for node in rest {
                match node {
                    Node::Flex { .. } => continue,
                    Node::Grid {
                        columns: n,
                        square: false,
                        ..
                    } => columns = columns.max(i32::from(*n)),
                    Node::Spacer { .. } => (),
                    _ => return None,
                }
                right.push(node);
            }
            if columns == 0 {
                return None;
            }
            let keys =
                columns * metrics.touch_target_minimum() + (columns - 1) * metrics.rule_thickness();
            Some((vec![board], right, available - keys))
        }
        // Keep the first action with its heading, and leave the wider
        // column for instructions containing long commands.
        [Node::Heading { .. }, Node::Button { .. }, Node::Section { .. }, Node::Quote { .. }, ..] =>
        {
            let (intro, commands) = nodes.split_at(2);
            Some((
                intro.iter().collect(),
                commands.iter().collect(),
                available * 2 / 5,
            ))
        }
        [banner @ Node::Banner { .. }, splash @ Node::Splash { .. }, controls @ ..]
            if !controls.is_empty() =>
        {
            let mut right = vec![banner];
            right.extend(controls);
            Some((vec![splash], right, available / 2))
        }
        _ => {
            if !matches!(
                nodes.first(),
                Some(Node::Heading { .. } | Node::Section { .. })
            ) {
                return None;
            }
            // A list keeps its own section title, including the count.
            let (intro, controls) = match nodes {
                [intro @ .., Node::Section { .. }, Node::Rows { .. }] => {
                    nodes.split_at(intro.len())
                }
                [intro @ .., Node::Rows { .. }] => nodes.split_at(intro.len()),
                _ => {
                    let at = nodes.iter().position(|n| matches!(n, Node::Flex { .. }))?;
                    let controls = &nodes[at + 1..];
                    if !controls
                        .iter()
                        .all(|n| matches!(n, Node::Button { .. } | Node::Band { .. }))
                    {
                        return None;
                    }
                    (&nodes[..at], controls)
                }
            };
            if intro.is_empty() || controls.is_empty() {
                return None;
            }
            Some((
                intro.iter().collect(),
                controls.iter().collect(),
                available / 2,
            ))
        }
    }
}

/// Keep the full description. Prefer a single line or two parallel blocks
/// when the latter take less room than the original title and summary.
pub(super) fn summary_inset(
    row: &Row,
    width: i32,
    padding: i32,
    face: Face,
    lines: &mut Vec<String>,
) -> i32 {
    let title = measure_text_in(&row.title, FontSize::Body, face).0;
    let inset = (width / 3).max(title + 2 * padding);
    if inset >= width {
        return 0;
    }
    let next = wrap_text(&row.summary, width - inset, FontSize::Caption);
    // A two-line caption can be shorter than one body line followed by
    // one caption. Compare heights rather than counting strings.
    let caption = FontSize::Caption.line_height();
    let stacked = FontSize::Body.line_height_in(face) + lines.len() as i32 * caption;
    if next.len() as i32 * caption < stacked {
        *lines = next;
        return inset;
    }
    0
}

#[cfg(test)]
mod tests {
    use crate::*;

    #[test]
    fn inline_actions_share_spare_width_before_breaking_a_word() {
        let metrics = DisplayMetrics {
            text_scale: TextScale::Huge,
            ..CLARA_BW_METRICS
        }
        .oriented(Orientation::Landscape);
        let labels = ["Tags", "Updates", "Manage"];
        let band = Node::Band {
            id: NodeId(1),
            align: BandAlign::Middle,
            slots: labels
                .iter()
                .zip(2..)
                .map(|(label, n)| {
                    BandSlot::fill(vec![Node::Button {
                        id: NodeId(n),
                        action: ActionId(n),
                        label: (*label).into(),
                        state: ControlState::Enabled,
                        emphasis: Emphasis::Inline,
                    }])
                })
                .collect(),
        };
        with_text_scale(metrics.text_scale, || {
            with_bar_room_given_up(|| {
                let widest = measure_text("Updates", FontSize::Body).0;
                let width = 3 * (widest - 1) + 2 * metrics.space(Space::Small);
                let mut layout = Layout::default();
                layout_flow_node(
                    &band,
                    0,
                    0,
                    width,
                    metrics.height,
                    0,
                    &metrics,
                    Face::Text,
                    &mut layout,
                );
                for (label, n) in labels.iter().zip(2..) {
                    let node = layout
                        .nodes
                        .iter()
                        .find(|node| node.kind.acts_on() == Some(ActionId(n)))
                        .unwrap();
                    assert_eq!(node.text_lines, [*label]);
                    assert_eq!(node.rect.y, layout.nodes[1].rect.y);
                }
            });
        });
    }

    #[test]
    fn setup_instructions_leave_the_last_action_visible_in_both_orientations() {
        let screen = Screen::new(1, vec![
            Node::Splash {
                id: NodeId(1), glyph: Some(Glyph::App), title: "No birds yet".into(),
                summary: "Birds shows what BirdNET-Go hears on a computer, drawn by Fugleramme. Start both there, then send the birds here.".into(),
            },
            Node::Section { id: NodeId(2), title: "On your computer".into(), value: None, link: None },
            Node::Quote { id: NodeId(3), depth: 0, role: QuoteRole::Command, text: "kobo birds listen --source http://localhost:8080".into(), fold: None },
            Node::Button { id: NodeId(4), action: ActionId(1), label: "Refresh".into(), state: ControlState::Enabled, emphasis: Emphasis::Normal },
        ]).with_top_bar(TopBar::new(NodeId(5), "Birds"));
        for orientation in [Orientation::Portrait, Orientation::Landscape] {
            let metrics = DisplayMetrics {
                text_scale: TextScale::Largest,
                ..CLARA_BW_METRICS
            }
            .oriented(orientation);
            let report = screen.diagnostics(&metrics, &Chrome::measuring(true));
            assert!(!report.has_errors(), "{:?}", report.issues);
            let r = report.layout.rect_of_action(ActionId(1)).unwrap();
            assert_eq!(
                report
                    .layout
                    .hit_test(r.x + r.width / 2, r.y + r.height / 2),
                Some(ActionId(1))
            );
        }
    }

    #[test]
    fn a_rotated_clue_board_keeps_the_two_control_rows_beside_it() {
        let surface = BoardSurface {
            columns: 5,
            row_start: 0,
            column_start: 0,
            cell_tenth_mm: 105,
            cells: (1..=25)
                .map(|n| BoardCell {
                    action: ActionId(n),
                    mark: BoardMark::Empty,
                    given: false,
                    selected: false,
                })
                .collect(),
            row_clues: (26..=30)
                .map(|n| BoardClue {
                    action: ActionId(n),
                    values: vec![2],
                })
                .collect(),
            column_clues: (31..=35)
                .map(|n| BoardClue {
                    action: ActionId(n),
                    values: vec![2],
                })
                .collect(),
        };
        let row = |first: u32, labels: [&str; 2]| Node::Band {
            id: NodeId(first + 10),
            align: BandAlign::Middle,
            slots: labels
                .into_iter()
                .zip(first..)
                .map(|(label, n)| {
                    BandSlot::new(
                        SlotWidth::Fill,
                        vec![Node::Button {
                            id: NodeId(n),
                            action: ActionId(n),
                            label: label.into(),
                            state: ControlState::Enabled,
                            emphasis: Emphasis::Primary,
                        }],
                    )
                })
                .collect(),
        };
        let screen = Screen::new(
            1,
            vec![
                Node::Secondary {
                    id: NodeId(1),
                    text: "0/25".into(),
                },
                Node::Board {
                    id: NodeId(2),
                    surface,
                },
                row(36, ["−", "+"]),
                row(38, ["Undo", "More"]),
            ],
        )
        .with_top_bar(TopBar::new(NodeId(3), "Harbor dawn"));
        for text_scale in TextScale::STEPS {
            let metrics = DisplayMetrics {
                text_scale,
                ..CLARA_BW_METRICS
            }
            .oriented(Orientation::Landscape);
            let check = screen.diagnostics(&metrics, &Chrome::measuring(true));
            assert!(!check.has_errors(), "{:?}", check.issues);
            for n in 1..=39 {
                let id = ActionId(n);
                let rect = check
                    .layout
                    .rect_of_action(id)
                    .expect("board, clues and controls visible");
                assert_eq!(
                    check
                        .layout
                        .hit_test(rect.x + rect.width / 2, rect.y + rect.height / 2),
                    Some(id)
                );
            }
        }
    }

    #[test]
    fn a_crowded_list_keeps_every_summary_and_touch_target_after_rotation() {
        let rows = (1..=7)
            .map(|n| {
                Row::new(
                    ActionId(n),
                    format!("Book {n}"),
                    format!("Chapter {n}"),
                    Glyph::Book,
                )
            })
            .collect();
        let screen = Screen::new(
            1,
            vec![Node::Rows {
                id: NodeId(1),
                rows,
            }],
        )
        .with_top_bar(TopBar::new(NodeId(2), "Library"));
        let metrics = DisplayMetrics {
            text_scale: TextScale::ExtraLarge,
            ..CLARA_BW_METRICS
        }
        .oriented(Orientation::Landscape);
        let diagnostics = screen.diagnostics(&metrics, &Chrome::measuring(true));
        assert!(!diagnostics.has_errors(), "{:?}", diagnostics.issues);
        let layout = diagnostics.layout;
        let mut bottom = layout.content.y;
        for n in 1..=7 {
            let action = ActionId(n);
            let r = layout.rect_of_action(action).expect("row remains visible");
            assert!(r.y >= bottom && r.height >= metrics.touch_target_minimum());
            assert_eq!(
                layout.hit_test(r.x + r.width / 2, r.y + r.height / 2),
                Some(action)
            );
            bottom = r.y + r.height;
            let text = |line: &str| {
                layout
                    .nodes
                    .iter()
                    .find(|node| node.text_lines.first().is_some_and(|s| s == line))
                    .unwrap()
                    .rect
            };
            let title = text(&format!("Book {n}"));
            let summary = text(&format!("Chapter {n}"));
            assert!(title.x + title.width <= summary.x || title.y + title.height <= summary.y);
            assert!(summary.y >= r.y && summary.y + summary.height <= bottom);
        }
        assert!(bottom <= layout.content.y + layout.content.height);
    }

    #[test]
    fn a_menu_and_its_primary_button_stay_tappable_in_separate_columns() {
        let rows = (1..=7)
            .map(|n| Row::new(ActionId(n), format!("Book {n}"), "Open", Glyph::Book))
            .collect();
        let screen = Screen::new(
            1,
            vec![
                Node::Heading {
                    id: NodeId(1),
                    text: "Shelf".into(),
                    level: 1,
                },
                Node::Secondary {
                    id: NodeId(2),
                    text: "Seven books".into(),
                },
                Node::Button {
                    id: NodeId(3),
                    action: ActionId(8),
                    label: "Read".into(),
                    state: ControlState::Enabled,
                    emphasis: Emphasis::Primary,
                },
                Node::Rows {
                    id: NodeId(4),
                    rows,
                },
            ],
        )
        .with_top_bar(TopBar::new(NodeId(5), "Library"));
        let metrics = DisplayMetrics {
            text_scale: TextScale::ExtraLarge,
            ..CLARA_BW_METRICS
        }
        .oriented(Orientation::Landscape);
        let diagnostics = screen.diagnostics(&metrics, &Chrome::measuring(true));
        assert!(!diagnostics.has_errors(), "{:?}", diagnostics.issues);
        let layout = diagnostics.layout;
        let primary = layout.rect_of_action(ActionId(8)).expect("primary button");
        for id in 1..=8 {
            let action = ActionId(id);
            let target = layout.rect_of_action(action).expect("control");
            if id != 8 {
                assert!(target.x >= primary.x + primary.width);
            }
            assert_eq!(
                layout.hit_test(target.x + target.width / 2, target.y + target.height / 2),
                Some(action)
            );
        }
    }
}
