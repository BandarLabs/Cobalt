//! How much of a page is left for the picture on it.
//!
//! The runtime places everything, so the room is asked of the layout itself:
//! the screen is laid out with a stand-in picture too wide for it, then one
//! too tall, and once more with the longest line the page can carry under the
//! picture. What the picture may take is then the same for every message, and
//! the board never moves or changes size while a puzzle is played.
use kobo_sdk::{Chrome, DisplayMetrics, PictureHandle, Screen, Space, TilePicture};
use kobo_ui::{LayoutKind, Rect};

/// A stand-in is only measured, never shown.
const STAND_IN: PictureHandle = PictureHandle(u32::MAX);

/// The width and height a picture may have on the screen `build` makes. It is
/// handed the picture and whether to set the longest line under it.
pub fn room(metrics: &DisplayMetrics, build: impl Fn(TilePicture, bool) -> Screen) -> (i32, i32) {
    let placed = |picture: TilePicture, line: bool| -> (Rect, i32) {
        let layout = build(picture, line).layout_with(metrics, &Chrome::measuring(true));
        let at = layout
            .nodes
            .iter()
            .position(|node| matches!(node.kind, LayoutKind::Picture(_)));
        let Some(at) = at else {
            return (Rect::default(), 0);
        };
        let picture = layout.nodes[at].rect;
        let foot = picture.y + picture.height;
        let under = layout.nodes[at..]
            .iter()
            .filter(|node| matches!(node.kind, LayoutKind::Secondary))
            .map(|node| node.rect.y + node.rect.height - foot)
            .max();
        (picture, under.unwrap_or(0))
    };
    let (wide, under) = placed(TilePicture::new(STAND_IN, 10_000, 10), true);
    let (tall, _) = placed(TilePicture::new(STAND_IN, 10, 10_000), false);
    let spare = if under > 0 {
        metrics.space(Space::Tight)
    } else {
        0
    };
    (wide.width, (tall.height - under - spare).max(1))
}
