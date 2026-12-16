//! The browser keeps history, page turns and tools on one strip when
//! the panel can fit every target at its physical minimum.
use super::{measure_text, DisplayMetrics, FontSize, Rect};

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
