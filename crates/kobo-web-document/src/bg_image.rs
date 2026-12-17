//! CSS `background-image` placement and compositing for one decoded bitmap.
//!
//! The engine never decodes. The style tree carries the image's authored URL
//! and its `background-size`, `-position` and `-repeat`; the painter emits a
//! `Command::BgImage` for the padding box in paint order; and whoever
//! rasterizes supplies a [`Bitmap`] for the node. A node with no bitmap paints
//! nothing, which is what the page did before this module existed.
//!
//! Basics only: one layer, padding box, no attachment/origin/space/round.
//! Scaling is nearest-neighbour from the bitmap that was supplied, so a
//! decoder that can render at the resolved size (SVG) should be asked for it.

/// One length of `background-size`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Dim {
    Auto,
    Px(u32),
    /// Whole percent of the painting area.
    Percent(u32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Size {
    Auto,
    Cover,
    Contain,
    Explicit(Dim, Dim),
}

/// One axis of `background-position`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Pos {
    /// Whole percent: 0 is left/top, 50 center, 100 right/bottom.
    Percent(i32),
    Px(i32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Spec {
    pub size: Size,
    pub x: Pos,
    pub y: Pos,
    pub repeat_x: bool,
    pub repeat_y: bool,
}

impl Spec {
    /// The CSS initial values: `auto`, `0% 0%`, `repeat`.
    pub const INITIAL: Self = Self {
        size: Size::Auto,
        x: Pos::Percent(0),
        y: Pos::Percent(0),
        repeat_x: true,
        repeat_y: true,
    };
}

/// A decoded image: straight (not premultiplied) RGBA, row-major.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Bitmap {
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.width > 0
            && self.height > 0
            && u64::try_from(self.rgba.len()).ok()
                == u64::from(self.width)
                    .checked_mul(u64::from(self.height))
                    .and_then(|n| n.checked_mul(4))
    }
}

fn dim(value: Dim, area: u32) -> Option<u32> {
    match value {
        Dim::Auto => None,
        Dim::Px(px) => Some(px),
        Dim::Percent(p) => u32::try_from(u64::from(area) * u64::from(p) / 100).ok(),
    }
}

fn scaled(value: u32, numerator: u32, denominator: u32) -> u32 {
    let n = (u64::from(value) * u64::from(numerator)).div_ceil(u64::from(denominator.max(1)));
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The size one tile is painted at, in CSS px, or `None` when it is empty.
#[must_use]
pub fn tile_size(size: Size, area: (u32, u32), intrinsic: (u32, u32)) -> Option<(u32, u32)> {
    let (aw, ah) = area;
    let (iw, ih) = intrinsic;
    if iw == 0 || ih == 0 {
        return None;
    }
    let tile = match size {
        Size::Auto => (iw, ih),
        Size::Cover | Size::Contain => {
            // Compare aw/iw with ah/ih without division.
            let width_limited = u64::from(aw) * u64::from(ih) <= u64::from(ah) * u64::from(iw);
            if width_limited == (size == Size::Contain) {
                (aw, scaled(ih, aw, iw))
            } else {
                (scaled(iw, ah, ih), ah)
            }
        }
        Size::Explicit(w, h) => match (dim(w, aw), dim(h, ah)) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, scaled(ih, w, iw)),
            (None, Some(h)) => (scaled(iw, h, ih), h),
            (None, None) => (iw, ih),
        },
    };
    (tile.0 > 0 && tile.1 > 0).then_some(tile)
}

fn offset(position: Pos, area: u32, tile: u32) -> i64 {
    match position {
        Pos::Px(px) => i64::from(px),
        Pos::Percent(p) => (i64::from(area) - i64::from(tile)) * i64::from(p) / 100,
    }
}

/// The tile's top-left, relative to the painting area's top-left.
#[must_use]
pub fn tile_origin(spec: &Spec, area: (u32, u32), tile: (u32, u32)) -> (i64, i64) {
    (
        offset(spec.x, area.0, tile.0),
        offset(spec.y, area.1, tile.1),
    )
}

/// Composites `bitmap` into `out`, a row-major surface of `bytes_per_pixel`
/// (3 or 4) channels where only the first three are written.
///
/// `area` is the painting area in CSS px on the surface (already shifted by
/// any scroll), `scale` the integer device scale, and `clip` the visible
/// device-pixel rectangle `(x0, y0, x1, y1)`. Nothing is painted for an
/// invalid bitmap or an empty tile.
#[allow(clippy::too_many_arguments)]
pub fn composite(
    out: &mut [u8],
    stride: u32,
    bytes_per_pixel: usize,
    clip: (i64, i64, i64, i64),
    scale: u32,
    area: (i64, i64, u32, u32),
    spec: &Spec,
    bitmap: &Bitmap,
) {
    if scale == 0 {
        return;
    }
    let axis = |n: i64| n.saturating_mul(i64::from(scale));
    composite_mapped(
        out,
        stride,
        bytes_per_pixel,
        clip,
        axis,
        axis,
        area,
        spec,
        bitmap,
    );
}

/// Composite on a panel whose CSS viewport covers a fractional number
/// of device pixels per CSS pixel. Map edges before clipping the tile.
#[allow(clippy::too_many_arguments)]
pub fn composite_mapped(
    out: &mut [u8],
    stride: u32,
    bytes_per_pixel: usize,
    clip: (i64, i64, i64, i64),
    x_px: impl Fn(i64) -> i64,
    y_px: impl Fn(i64) -> i64,
    area: (i64, i64, u32, u32),
    spec: &Spec,
    bitmap: &Bitmap,
) {
    let bytes_per_pixel = match bytes_per_pixel {
        3 => 3_i64,
        4 => 4_i64,
        _ => return,
    };
    if !bitmap.is_valid() {
        return;
    }
    let Some(tile) = tile_size(spec.size, (area.2, area.3), (bitmap.width, bitmap.height)) else {
        return;
    };
    let (rel_x, rel_y) = tile_origin(spec, (area.2, area.3), tile);
    let origin_x = x_px(area.0 + rel_x);
    let origin_y = y_px(area.1 + rel_y);
    let tile_w = (x_px(area.0 + rel_x + i64::from(tile.0)) - origin_x).max(1);
    let tile_h = (y_px(area.1 + rel_y + i64::from(tile.1)) - origin_y).max(1);
    let x0 = x_px(area.0).max(clip.0);
    let y0 = y_px(area.1).max(clip.1);
    let x1 = x_px(area.0 + i64::from(area.2)).min(clip.2);
    let y1 = y_px(area.1 + i64::from(area.3)).min(clip.3);
    let (bw, bh) = (i64::from(bitmap.width), i64::from(bitmap.height));
    for y in y0..y1 {
        let mut ty = y - origin_y;
        if spec.repeat_y {
            ty = ty.rem_euclid(tile_h);
        } else if ty < 0 || ty >= tile_h {
            continue;
        }
        let sy = ty * bh / tile_h;
        for x in x0..x1 {
            let mut tx = x - origin_x;
            if spec.repeat_x {
                tx = tx.rem_euclid(tile_w);
            } else if tx < 0 || tx >= tile_w {
                continue;
            }
            let sx = tx * bw / tile_w;
            let (Ok(si), Ok(di)) = (
                usize::try_from((sy * bw + sx) * 4),
                usize::try_from((y * i64::from(stride) + x) * bytes_per_pixel),
            ) else {
                continue;
            };
            let (Some(px), Some(dst)) = (bitmap.rgba.get(si..si + 4), out.get_mut(di..di + 3))
            else {
                continue;
            };
            let a = u32::from(px[3]);
            if a == 0 {
                continue;
            }
            for c in 0..3 {
                let mixed = u32::from(px[c]) * a + u32::from(dst[c]) * (255 - a);
                dst[c] = u8::try_from((mixed + 127) / 255).unwrap_or(u8::MAX);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(width: u32, height: u32, rgba: [u8; 4]) -> Bitmap {
        Bitmap {
            width,
            height,
            rgba: rgba.repeat((width * height) as usize),
        }
    }

    fn surface(w: u32, h: u32) -> Vec<u8> {
        vec![255; (w * h * 3) as usize]
    }

    fn px(out: &[u8], w: u32, x: u32, y: u32) -> [u8; 3] {
        let i = ((y * w + x) * 3) as usize;
        [out[i], out[i + 1], out[i + 2]]
    }

    #[test]
    fn tile_sizes_follow_css() {
        let area = (100, 50);
        let image = (20, 10);
        assert_eq!(tile_size(Size::Auto, area, image), Some((20, 10)));
        assert_eq!(tile_size(Size::Cover, area, image), Some((100, 50)));
        assert_eq!(tile_size(Size::Cover, (100, 100), image), Some((200, 100)));
        assert_eq!(tile_size(Size::Contain, (100, 100), image), Some((100, 50)));
        assert_eq!(
            tile_size(Size::Explicit(Dim::Px(40), Dim::Auto), area, image),
            Some((40, 20))
        );
        assert_eq!(
            tile_size(Size::Explicit(Dim::Auto, Dim::Percent(50)), area, image),
            Some((50, 25))
        );
        assert_eq!(
            tile_size(Size::Explicit(Dim::Px(0), Dim::Px(5)), area, image),
            None
        );
        assert_eq!(tile_size(Size::Auto, area, (0, 10)), None);
    }

    #[test]
    fn no_repeat_places_the_tile_by_position() {
        let mut out = surface(10, 10);
        let spec = Spec {
            size: Size::Auto,
            x: Pos::Percent(100),
            y: Pos::Px(2),
            repeat_x: false,
            repeat_y: false,
        };
        composite(
            &mut out,
            10,
            3,
            (0, 0, 10, 10),
            1,
            (0, 0, 10, 10),
            &spec,
            &solid(4, 3, [255, 0, 0, 255]),
        );
        assert_eq!(px(&out, 10, 6, 2), [255, 0, 0]);
        assert_eq!(px(&out, 10, 9, 4), [255, 0, 0]);
        assert_eq!(px(&out, 10, 5, 2), [255, 255, 255]);
        assert_eq!(px(&out, 10, 6, 1), [255, 255, 255]);
        assert_eq!(px(&out, 10, 6, 5), [255, 255, 255]);
    }

    #[test]
    fn repeat_covers_the_area_and_stays_inside_it_and_the_clip() {
        let mut out = surface(10, 10);
        let spec = Spec::INITIAL;
        // Area is x 2..8, y 2..8; clip cuts it further to x < 6.
        composite(
            &mut out,
            10,
            3,
            (0, 0, 6, 10),
            1,
            (2, 2, 6, 6),
            &spec,
            &solid(2, 2, [0, 0, 255, 255]),
        );
        assert_eq!(px(&out, 10, 2, 2), [0, 0, 255]);
        assert_eq!(px(&out, 10, 5, 7), [0, 0, 255]);
        assert_eq!(px(&out, 10, 6, 2), [255, 255, 255]);
        assert_eq!(px(&out, 10, 1, 2), [255, 255, 255]);
        assert_eq!(px(&out, 10, 2, 8), [255, 255, 255]);
    }

    #[test]
    fn straight_alpha_blends_and_zero_alpha_is_untouched() {
        let mut out = surface(2, 1);
        let bitmap = Bitmap {
            width: 2,
            height: 1,
            rgba: vec![0, 0, 0, 128, 0, 0, 0, 0],
        };
        let spec = Spec {
            repeat_x: false,
            repeat_y: false,
            ..Spec::INITIAL
        };
        composite(
            &mut out,
            2,
            3,
            (0, 0, 2, 1),
            1,
            (0, 0, 2, 1),
            &spec,
            &bitmap,
        );
        assert_eq!(px(&out, 2, 0, 0), [127, 127, 127]);
        assert_eq!(px(&out, 2, 1, 0), [255, 255, 255]);
    }

    #[test]
    fn fractional_zoom_maps_both_tile_edges_before_clipping() {
        let mut out = surface(8, 8);
        let spec = Spec {
            repeat_x: false,
            repeat_y: false,
            ..Spec::INITIAL
        };
        // At 2.5x the CSS interval [1, 2) spans device pixels 2, 3 and 4.
        composite_mapped(
            &mut out,
            8,
            3,
            (3, 0, 8, 8),
            |x| x * 5 / 2,
            |y| y * 5 / 2,
            (1, 1, 2, 2),
            &spec,
            &solid(1, 1, [0, 255, 0, 255]),
        );
        assert_eq!(px(&out, 8, 2, 3), [255; 3]);
        assert_eq!(px(&out, 8, 3, 2), [0, 255, 0]);
        assert_eq!(px(&out, 8, 4, 4), [0, 255, 0]);
        assert_eq!(px(&out, 8, 5, 4), [255; 3]);
    }

    #[test]
    fn device_scale_scales_the_tile_and_invalid_bitmaps_paint_nothing() {
        let mut out = surface(8, 8);
        let spec = Spec {
            size: Size::Explicit(Dim::Px(2), Dim::Px(2)),
            repeat_x: false,
            repeat_y: false,
            ..Spec::INITIAL
        };
        composite(
            &mut out,
            8,
            3,
            (0, 0, 8, 8),
            2,
            (0, 0, 2, 2),
            &spec,
            &solid(1, 1, [0, 255, 0, 255]),
        );
        assert_eq!(px(&out, 8, 3, 3), [0, 255, 0]);
        assert_eq!(px(&out, 8, 4, 0), [255, 255, 255]);
        let before = out.clone();
        let broken = Bitmap {
            width: 2,
            height: 2,
            rgba: vec![0; 3],
        };
        composite(
            &mut out,
            8,
            3,
            (0, 0, 8, 8),
            1,
            (0, 0, 8, 8),
            &spec,
            &broken,
        );
        assert_eq!(out, before);
    }
}
