//! The browser keeps history, page turns and tools on one strip when
//! the panel can fit every target at its physical minimum.
use super::{
    fill_clipped, measure_text, tone, ActionId, DisplayMetrics, FontSize, Layout, LayoutKind,
    LayoutNode, NodeId, Rect, Surface,
};

pub(super) fn position(metrics: &DisplayMetrics) -> Option<Rect> {
    // Pagination measures a two-page placeholder before the total is known.
    // Reserve five digits per u16 so a longer document cannot push the
    // controls onto a second row after the page raster has been sized.
    let label = measure_text("88888 of 88888", FontSize::Caption).0;
    let minimum = metrics.touch_target_minimum();
    let centre = label + 2 * (minimum + metrics.tenth_mm(15));
    let slot = ((metrics.width - centre) / 5).min(metrics.tenth_mm(118));
    if slot < minimum || FontSize::Caption.line_height() > metrics.top_bar_height() {
        return None;
    }
    let height = metrics.top_bar_height();
    Some(Rect {
        x: 3 * slot,
        y: metrics.height - height,
        width: metrics.width - 5 * slot,
        height,
    })
}

pub(super) fn mark(rect: Rect, metrics: &DisplayMetrics) -> Rect {
    let side = metrics.tenth_mm(40).min(rect.height).min(rect.width);
    Rect {
        x: rect.x + (rect.width - side) / 2,
        y: rect.y + (rect.height - side) / 2,
        width: side,
        height: side,
    }
}

pub(super) fn scrollbar(
    layout: &mut Layout,
    metrics: &DisplayMetrics,
    top: i32,
    bottom: i32,
    fraction: u16,
    position: Option<(u16, u16)>,
) {
    let of = position.map_or(u16::MAX, |(_, total)| total);
    // The whole outside margin accepts a tap, but only its edge carries ink.
    let width = metrics.screen_margin().max(1);
    let inset = width / 3;
    let height = bottom - top - 2 * inset;
    if height <= width || of <= 1 {
        return;
    }
    layout.nodes.push(LayoutNode {
        id: NodeId(0),
        rect: Rect {
            x: metrics.width - width,
            y: top + inset,
            width,
            height,
        },
        kind: LayoutKind::BrowserScroll { fraction, of },
        // Keep the progress label in the layout for inspection even though
        // the narrow track draws the progress graphically.
        text_lines: position.map_or_else(Vec::new, |(page, total)| {
            vec![super::language::position(page, total)]
        }),
    });
}

fn thumb_height(rect: Rect, of: u16) -> i32 {
    (rect.height / i32::from(of.max(1)))
        .max(2 * rect.width)
        .min(rect.height / 2)
        .max(1)
}

// E ink only needs one repaint, at the release point of a tap or drag.
// Measure from the centre of the thumb so its two stops are reachable.
pub(super) fn seek(rect: Rect, y: i32, of: u16) -> ActionId {
    let thumb = thumb_height(rect, of);
    let travel = (rect.height - thumb).max(1);
    let offset = (y - rect.y - thumb / 2).clamp(0, travel);
    let fraction =
        (i64::from(offset) * i64::from(u16::MAX) + i64::from(travel / 2)) / i64::from(travel);
    ActionId(ActionId::BROWSER_SCROLL_BASE + u32::try_from(fraction).unwrap_or_default())
}

pub(super) fn draw_scrollbar(
    surface: &mut Surface,
    area: Rect,
    fraction: u16,
    of: u16,
    clip: Rect,
) {
    let width = (area.width / 5).max(3);
    let x = area.x + area.width - width - width / 2;
    let thumb = thumb_height(area, of);
    let offset = (area.height - thumb) * i32::from(fraction) / i32::from(u16::MAX);
    let track = (width / 3).max(1);
    fill_clipped(
        surface,
        Rect {
            x: x + (width - track) / 2,
            width: track,
            ..area
        },
        tone::RULE_LIGHT,
        clip,
    );
    fill_clipped(
        surface,
        Rect {
            x,
            y: area.y + offset,
            width,
            height: thumb,
        },
        tone::INK,
        clip,
    );
}
