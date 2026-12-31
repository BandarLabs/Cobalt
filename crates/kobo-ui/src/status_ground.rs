//! The status row over a page that is one colour from the top edge.
//!
//! The clock and the battery are set in ink on paper above every screen. Over
//! a home page whose own top is a band of colour that made a white strip with
//! a coloured one under it, two bars where there is one. So where a picture as
//! wide as the panel begins right under the row, the row stands on the
//! picture's own top colour instead.
//!
//! Only the shell draws the row and only the shell decides this, by looking at
//! what is there. An application cannot hide what the row says: whatever the
//! colour, the ink is turned to paper or left as ink, never anything between.
use super::{luma, DisplayMetrics, Layout, LayoutKind, Pictures, Rect, Surface};

/// The colour the row stands on, when the page under it has one.
pub(super) fn under(
    layout: &Layout,
    metrics: &DisplayMetrics,
    pictures: &dyn Pictures,
) -> Option<[u8; 3]> {
    let row = layout
        .nodes
        .iter()
        .find(|node| matches!(node.kind, LayoutKind::StatusBand))?
        .rect;
    let handle = layout.nodes.iter().find_map(|node| match node.kind {
        LayoutKind::Picture(handle)
            if node.rect.x == 0
                && node.rect.width == metrics.width
                && node.rect.y == row.y + row.height =>
        {
            Some(handle)
        }
        _ => None,
    })?;
    let picture = pictures.get(handle)?;
    let across = usize::try_from(picture.width).ok()?;
    // One colour all along its top, or it is a photograph and not a band.
    let line = picture.grey.get(..across)?;
    if line.iter().any(|grey| *grey != line[0]) {
        return None;
    }
    Some(
        picture
            .colour
            .and_then(|rgb| rgb.get(..3))
            .map_or([line[0]; 3], |rgb| [rgb[0], rgb[1], rgb[2]]),
    )
}

/// Whether what is right under the row stays as it is drawn on a dark screen.
/// It does not when the page turns and the band with it.
pub(super) fn stays(layout: &Layout, metrics: &DisplayMetrics) -> bool {
    let under = metrics.status_band_height();
    let touches = |part: &Rect| {
        part.y <= under
            && part.y + part.height > under
            && part.x <= 0
            && part.width >= metrics.width
    };
    if layout.turned_pictures.iter().any(touches) {
        return layout.kept_parts.iter().any(touches);
    }
    true
}

/// Puts the row, just painted in ink on paper, on `ground`.
///
/// Worked out from each pixel and not repainted, so whatever the row comes to
/// hold is carried over with it.
pub(super) fn stand(surface: &mut Surface, row: Rect, clip: Rect, ground: [u8; 3]) {
    if ground == [255; 3] {
        // It was painted on paper to begin with.
        return;
    }
    let ink = if luma(ground) < 128 { 255 } else { 0 };
    // A grey is laid down as one. Mixing it in as a colour gives the surface a
    // colour plane, and with one every picture after it is drawn a pixel at a
    // time: a page as large as the panel took a third of a second longer on a
    // reader that shows no colour at all.
    let grey = ground[0] == ground[1] && ground[1] == ground[2];
    for y in row.y.max(clip.y)..(row.y + row.height).min(clip.y + clip.height) {
        for x in row.x.max(clip.x)..(row.x + row.width).min(clip.x + clip.width) {
            let Some(paper) = surface.grey_at(x, y) else {
                continue;
            };
            let mixed = ground.map(|part| {
                let part = u16::from(part) * u16::from(paper) + ink * u16::from(255 - paper);
                u8::try_from(part / 255).unwrap_or(u8::MAX)
            });
            if grey {
                surface.blend(x, y, mixed[0], 255);
            } else {
                surface.blend_colour(x, y, mixed, 255);
            }
        }
    }
}
