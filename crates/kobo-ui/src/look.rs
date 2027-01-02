//! How a page's own controls and headings are drawn: its titles, the heading
//! over a section, tabs, choices, switches, steppers, notices and buttons.
//!
//! A page is paginated by the application that wrote it, against the heights
//! this crate had when that application was built. So nothing here changes how
//! tall a component is. What was a small grey label with a line through its
//! middle is a heading over a line in the same room, and a list that filled a
//! page to its last row still does.
//!
//! An application built before [`Typography::Fine`] keeps the drawing it was
//! measured against, as it does everywhere else.

use super::{
    draw_centered, draw_text, fill_clipped, fill_rounded_clipped, max, measure_text, min, one_line,
    stroke_rounded_clipped, tone, typography, with_strong_type, BarAction, ControlState,
    DisplayMetrics, Emphasis, Face, FontSize, Layout, LayoutKind, LayoutNode, NodeId, Paint, Rect,
    Space, Surface, Typography, BUTTON_RADIUS_TENTH_MM, MAX_LAYOUT_NODES,
};

/// The corner of a dialog and of a card slid over the page, in tenths of a
/// millimetre. Rounder than a button's, as the larger of two shapes one inside
/// the other has to be for their corners to look alike.
const SHEET_RADIUS_TENTH_MM: i32 = 20;
/// The corner it had before, which an older application keeps.
const OLD_SHEET_RADIUS_TENTH_MM: i32 = 15;
/// The corner of a sheet on the screen being painted. What is drawn around it
/// and what is masked behind it have to agree on it.
pub(crate) fn sheet_radius() -> i32 {
    if current() {
        SHEET_RADIUS_TENTH_MM
    } else {
        OLD_SHEET_RADIUS_TENTH_MM
    }
}

/// Whether the screen being laid out or painted is drawn this way.
pub(crate) fn current() -> bool {
    typography() >= Typography::Fine
}

/// Runs `body` with its titles in the heavier serif, on a screen drawn this
/// way. Measuring and drawing both go through here, so a title is never cut
/// to fit in one weight and then drawn in the other.
pub(crate) fn with_title<T>(body: impl FnOnce() -> T) -> T {
    if current() {
        with_strong_type(body)
    } else {
        body()
    }
}

/// The distance from the top of a line to what its letters stand on.
fn ascent(size: FontSize) -> i32 {
    size.ascent_in(Face::Text)
        .unwrap_or_else(|| size.line_height() * 4 / 5)
}

/// How much further the heavier serif starts its letters below the top of a
/// line. A label that is drawn in it within the height of a regular one is
/// raised by this, so that both stand on the same line and no descender falls
/// out of the room that is painted again with it.
pub(crate) fn title_drop(size: FontSize) -> i32 {
    with_title(|| ascent(size)) - ascent(size)
}

/// How far above its own line a section's heading reaches. The heading is set
/// larger than the count beside it and stands on the same line, so the extra
/// is taken out of the room the section already kept above itself.
pub(crate) fn section_rise(lead: i32) -> i32 {
    let taller = with_strong_type(|| ascent(FontSize::Body)) - ascent(FontSize::Caption);
    taller.clamp(0, max(0, lead))
}

/// A section's heading, cut to `room`, and the size it is set at.
///
/// A long one goes down to the size sections had before it loses a word: at
/// the largest text setting the end of "Controls that have a picture" is worth
/// more than its size.
pub(crate) fn section_title(title: &str, room: i32) -> (String, FontSize) {
    with_strong_type(|| {
        let size = if measure_text(title, FontSize::Body).0 <= room {
            FontSize::Body
        } else {
            FontSize::Caption
        };
        (one_line(title, room, size), size)
    })
}

/// Whether `title` can head a section `width` wide without losing a word.
#[must_use]
pub fn heads_a_section(title: &str, width: i32) -> bool {
    with_strong_type(|| measure_text(title, FontSize::Body).0 <= width)
}

/// Paints a section's heading, and its count at the far end of the same line.
pub(crate) fn draw_section(surface: &mut Surface, node: &LayoutNode, gap: i32, clip: Rect) {
    let rect = node.rect;
    let value_y = rect.y + rect.height - FontSize::Caption.line_height();
    let baseline = value_y + ascent(FontSize::Caption);
    let mut room = rect.width;
    if let Some(value) = node.text_lines.get(1) {
        let width = min(measure_text(value, FontSize::Caption).0, rect.width);
        draw_text(
            surface,
            value,
            rect.x + rect.width - width,
            value_y,
            FontSize::Caption,
            tone::MUTED,
            clip,
        );
        room -= width + gap;
    }
    let title = node.text_lines.first().map_or("", String::as_str);
    let (title, size) = section_title(title, room);
    with_strong_type(|| {
        draw_text(
            surface,
            &title,
            rect.x,
            baseline - ascent(size),
            size,
            tone::INK,
            clip,
        );
    });
}

/// Draws the lines that say where a list begins and where one switch ends and
/// the next starts.
///
/// Done once the page is laid out, because a heading does not know what comes
/// after it: over a list it stands on a line, and over a single control the
/// line would only underline the heading.
pub(crate) fn rule_lists(layout: &mut Layout, metrics: &DisplayMetrics) {
    if !current() {
        return;
    }
    let rule = metrics.rule_thickness();
    let mut ruled: Vec<(usize, LayoutNode)> = Vec::new();
    for (index, node) in layout.nodes.iter().enumerate() {
        let next = || {
            layout.nodes[index + 1..]
                .iter()
                .find(|next| {
                    !matches!(
                        next.kind,
                        LayoutKind::SectionLink(_)
                            | LayoutKind::Spacer
                            | LayoutKind::PagedList
                            | LayoutKind::ToggleLabel(_)
                            | LayoutKind::ToggleSwitch(..)
                            | LayoutKind::RowSummary
                    )
                })
                .filter(|next| next.rect.y >= node.rect.y + node.rect.height)
        };
        // A section with a link beside it is narrower than the list under it.
        let mut width = node.rect.width;
        let y = match node.kind {
            LayoutKind::Section => next()
                .filter(|next| {
                    matches!(
                        next.kind,
                        LayoutKind::Row(_) | LayoutKind::Toggle(..) | LayoutKind::OptionRow(..)
                    )
                })
                // As far above the first row as the lines between rows are
                // above the ones after it, so a cover does not touch it.
                .map(|next| {
                    width = max(width, next.rect.width);
                    max(
                        node.rect.y + node.rect.height,
                        next.rect.y - metrics.space(Space::Tight),
                    )
                }),
            LayoutKind::Toggle(..) => next()
                .filter(|next| matches!(next.kind, LayoutKind::Toggle(..)))
                .map(|next| (node.rect.y + node.rect.height + next.rect.y - rule) / 2),
            LayoutKind::Banner(_) => Some(node.rect.y + node.rect.height - rule),
            _ => None,
        };
        if let Some(y) = y {
            ruled.push((
                index + 1,
                LayoutNode {
                    id: node.id,
                    rect: Rect {
                        y,
                        width,
                        height: rule,
                        ..node.rect
                    },
                    kind: LayoutKind::RowRule,
                    text_lines: Vec::new(),
                },
            ));
        }
    }
    for (at, rule) in ruled.into_iter().rev() {
        if layout.nodes.len() >= MAX_LAYOUT_NODES {
            break;
        }
        layout.nodes.insert(at, rule);
    }
}

/// Where tabs stand when each is as wide as its name: from the left, a finger
/// apart. `None` when they do not all fit, and they share the width equally.
pub(crate) fn tab_slots(
    labels: &[i32],
    (x, width): (i32, i32),
    metrics: &DisplayMetrics,
) -> Option<Vec<(i32, i32)>> {
    let gap = metrics.tenth_mm(50);
    let widest = |label: i32| max(label + gap, metrics.touch_target_minimum());
    let first = labels.first().copied()?;
    // The first name lines up with the page, so its target begins in the
    // margin beside it.
    let mut at = x - (widest(first) - first) / 2;
    let slots: Vec<(i32, i32)> = labels
        .iter()
        .map(|&label| {
            let slot = (at, widest(label));
            at += slot.1;
            slot
        })
        .collect();
    let (last, last_width) = *slots.last()?;
    let end = last + last_width - (last_width - labels.last()?) / 2;
    (slots[0].0 >= 0 && end <= x + width).then_some(slots)
}

/// One chip, or one part of a control that holds a single value.
///
/// Parts that touch are drawn as one box: its ends are round, and only a fine
/// line stands between one part and the next.
pub(crate) fn draw_chip(
    surface: &mut Surface,
    rect: Rect,
    (left, right): (bool, bool),
    selected: Option<Paint>,
    metrics: &DisplayMetrics,
    clip: Rect,
) {
    let radius = metrics.tenth_mm(BUTTON_RADIUS_TENTH_MM);
    let joined = left || right;
    // The same box reaching past the edges it shares, cut off at them.
    let (before, after) = (radius * i32::from(left), radius * i32::from(right));
    let whole = Rect {
        x: rect.x - before,
        width: rect.width + before + after,
        ..rect
    };
    let Some(clip) = clip.intersection(rect) else {
        return;
    };
    if let Some(paint) = selected {
        fill_rounded_clipped(surface, whole, radius, paint, clip);
    }
    if selected.is_none() || joined {
        let (paint, border) = match selected {
            Some(paint) => (paint, metrics.button_border()),
            None if joined => (Paint::Grey(tone::INK), metrics.button_border()),
            None => (Paint::Grey(tone::MUTED), metrics.rule_thickness()),
        };
        stroke_rounded_clipped(surface, whole, radius, paint, border, clip);
    }
    if left && selected.is_none() {
        let border = metrics.button_border();
        fill_clipped(
            surface,
            Rect {
                y: rect.y + border,
                width: metrics.rule_thickness(),
                height: rect.height - 2 * border,
                ..rect
            },
            tone::RULE,
            clip,
        );
    }
}

/// The box round a stepper's plus or minus, inside the square a finger has.
pub(crate) fn stepper_box(rect: Rect, metrics: &DisplayMetrics) -> Rect {
    let height = min(rect.height, metrics.tenth_mm(74));
    Rect {
        y: rect.y + (rect.height - height) / 2,
        height,
        ..rect
    }
}

/// How a button that carries no weight of its own is outlined.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Outline {
    /// Round the whole control: one of several side by side or one under the
    /// other, whose edges line up.
    Whole,
    /// Round its words, at the left of the page where the words above it are.
    Words,
    /// Round its words, in the middle under a message that is centred.
    Centred,
}

/// Works out the box of every outlined control, which for a plain button takes
/// knowing what is beside it. `pinned` is the action at the foot of the panel.
pub(crate) fn box_controls(layout: &mut Layout, pinned: Option<NodeId>, metrics: &DisplayMetrics) {
    if !current() {
        return;
    }
    let centred = layout
        .nodes
        .iter()
        .any(|node| matches!(node.kind, LayoutKind::SplashTitle));
    let column = layout
        .nodes
        .iter()
        .find(|node| node.kind == LayoutKind::Overlay)
        .map_or(layout.content.width, |node| node.rect.width);
    let plain = |node: &LayoutNode| matches!(node.kind, LayoutKind::Button(_, _, Emphasis::Normal));
    let boxes: Vec<(Rect, Rect)> = layout
        .nodes
        .iter()
        .enumerate()
        .filter_map(|(index, node)| {
            let outline = match node.kind {
                LayoutKind::Button(_, _, Emphasis::Normal) => {
                    let neighbour = |at: Option<usize>| {
                        at.and_then(|at| layout.nodes.get(at)).is_some_and(|other| {
                            plain(other)
                                && other.rect.x == node.rect.x
                                && other.rect.width == node.rect.width
                        })
                    };
                    if pinned == Some(node.id)
                        || node.rect.width * 3 < column * 2
                        || neighbour(index.checked_sub(1))
                        || neighbour(Some(index + 1))
                    {
                        Outline::Whole
                    } else if centred {
                        Outline::Centred
                    } else {
                        Outline::Words
                    }
                }
                LayoutKind::Button(_, ControlState::Disabled, emphasis)
                    if emphasis != Emphasis::Inline =>
                {
                    Outline::Whole
                }
                LayoutKind::RowButton(_) | LayoutKind::BannerAction(_) => Outline::Words,
                LayoutKind::StepperControl(..) => {
                    return Some((node.rect, stepper_box(node.rect, metrics)));
                }
                _ => return None,
            };
            Some((
                node.rect,
                button_box(node.rect, &node.text_lines, outline, metrics),
            ))
        })
        .collect();
    layout.boxes.extend(boxes);
}

/// Where a button's outline goes inside its target.
fn button_box(rect: Rect, lines: &[String], outline: Outline, metrics: &DisplayMetrics) -> Rect {
    let size = FontSize::Body;
    let words = size.line_height() * i32::try_from(lines.len()).unwrap_or(1);
    let height = min(
        rect.height,
        words + metrics.tenth_mm(if outline == Outline::Whole { 46 } else { 30 }),
    );
    let width = match outline {
        Outline::Whole => rect.width,
        Outline::Words | Outline::Centred => lines
            .iter()
            .map(|line| measure_text(line, size).0)
            .max()
            .unwrap_or(0)
            .saturating_add(2 * metrics.tenth_mm(28))
            .max(metrics.touch_target_default())
            .min(rect.width),
    };
    Rect {
        x: rect.x
            + if outline == Outline::Centred {
                (rect.width - width) / 2
            } else {
                0
            },
        y: rect.y + (rect.height - height) / 2,
        width,
        height,
    }
}

/// A button that is neither the one the page is for nor part of a sentence,
/// in the box [`box_controls`] gave it.
pub(crate) fn draw_button(
    surface: &mut Surface,
    field: Rect,
    lines: &[String],
    state: ControlState,
    metrics: &DisplayMetrics,
    clip: Rect,
) {
    let enabled = state.is_enabled();
    stroke_rounded_clipped(
        surface,
        field,
        metrics.tenth_mm(BUTTON_RADIUS_TENTH_MM),
        if enabled { tone::INK } else { tone::RULE },
        metrics.button_border(),
        clip,
    );
    draw_centered(
        surface,
        lines,
        field,
        FontSize::Body,
        if enabled { tone::INK } else { tone::MUTED },
        clip,
    );
}

/// The widths of the three keys at the foot of the keyboard, left to right:
/// the one that changes the letters, the space bar, and the one that is done.
///
/// The last keeps the third of the row it has always had, because its word is
/// the application's and can be a long one.
pub(crate) fn foot_keys(width: i32, gutter: i32) -> [(i32, i32); 3] {
    let keys = width - 2 * gutter;
    let first = keys * 2 / 9;
    let last = keys / 3;
    [
        (0, first),
        (first + gutter, keys - first - last),
        (width - last, last),
    ]
}

/// The room inside a dialog's edge.
pub(crate) fn dialog_padding(roomy: bool, metrics: &DisplayMetrics) -> i32 {
    metrics.space(if roomy { Space::Medium } else { Space::Small })
}

/// Whether an action bar holds two verbs that each fit a button half as wide
/// as the page. One with a mark over its word keeps the mark, and three or
/// more are words in a row: outlined, they would be a row of small boxes.
pub(crate) fn pairs(verbs: &[BarAction], metrics: &DisplayMetrics) -> bool {
    current()
        && verbs.len() == 2
        && verbs.iter().all(|verb| {
            let room = paired_verb(
                Rect {
                    x: 0,
                    y: 0,
                    width: metrics.width / 2,
                    height: metrics.nav_bar_height(),
                },
                metrics,
            )
            .width
                - 2 * metrics.space(Space::Small);
            verb.glyph.is_none() && measure_text(&verb.label, FontSize::Body).0 <= room
        })
}

/// Where the outline of one of two verbs stands in its half of the bar: from
/// the page's margin to the gap between them.
pub(crate) fn paired_verb(half: Rect, metrics: &DisplayMetrics) -> Rect {
    let margin = metrics.screen_margin();
    let gap = metrics.space(Space::Small) / 2;
    let first = half.x == 0;
    let height = min(
        half.height,
        FontSize::Body.line_height() + metrics.tenth_mm(46),
    );
    Rect {
        x: half.x + if first { margin } else { gap },
        y: half.y + (half.height - height) / 2,
        width: half.width - margin - gap,
        height,
    }
}
