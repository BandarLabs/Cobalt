//! Choosing which parts of a screen to paint first. The caller knows which
//! rows are visible, cached or waiting for pictures. Distance is in CSS pixels.

/// A visible frame paints the whole batch in order. Background work can
/// stop at any tile, so it only needs the nearest one and no allocation.
pub struct TilePlan<T>(Pending<T>);
enum Pending<T> {
    Visible(Vec<(f32, T)>),
    Ahead(Option<(f32, T)>),
}

impl<T> TilePlan<T> {
    /// Consider a pending tile. For a moving sheet, measure both centers
    /// in that sheet's coordinates. Favor the direction of travel.
    pub fn offer(&mut self, tile: T, center: f32, middle: f32, speed: f32) {
        let mut distance = (center - middle).abs();
        if speed != 0.0 && (center > middle) != (speed > 0.0) {
            distance *= 2.0;
        }
        match &mut self.0 {
            Pending::Visible(work) => work.push((distance, tile)),
            Pending::Ahead(best) => {
                if best.as_ref().is_none_or(|b| distance < b.0) {
                    *best = Some((distance, tile));
                }
            }
        }
    }
    /// Ties keep the original layer and row order.
    pub fn visible(visit: &mut dyn FnMut(&mut Self)) -> impl Iterator<Item = T> {
        let mut plan = Self(Pending::Visible(Vec::new()));
        visit(&mut plan);
        let Pending::Visible(mut work) = plan.0 else {
            unreachable!()
        };
        work.sort_by(|a, b| a.0.total_cmp(&b.0));
        work.into_iter().map(|(_, tile)| tile)
    }
    pub fn nearest(visit: impl FnOnce(&mut Self)) -> Option<T> {
        let mut plan = Self(Pending::Ahead(None));
        visit(&mut plan);
        let Pending::Ahead(best) = plan.0 else {
            unreachable!()
        };
        best.map(|(_, tile)| tile)
    }
}

/// Expand packed RGB into an opaque layer before applying coverage.
pub fn opaque_rgba(rgb: &[u8]) -> Vec<u8> {
    let mut out = vec![0; rgb.len() / 3 * 4];
    for (pixel, color) in out.chunks_exact_mut(4).zip(rgb.chunks_exact(3)) {
        pixel.copy_from_slice(&[color[0], color[1], color[2], 255]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rank_once_matches_repeated_nearest_including_ties() {
        for speed in [-10.0, 0.0, 10.0] {
            let mut remaining = vec![(0, 20.0), (1, 0.0), (2, 15.0), (3, 15.0), (4, 28.0)];
            let mut work = TilePlan::visible(&mut |plan| {
                for &(tile, y) in &remaining {
                    plan.offer(tile, y, 10.0, speed);
                }
            });
            while let Some(expected) = TilePlan::nearest(|plan| {
                for &(tile, y) in &remaining {
                    plan.offer(tile, y, 10.0, speed);
                }
            }) {
                assert_eq!(work.next(), Some(expected));
                remaining.retain(|p| p.0 != expected);
            }
            assert_eq!(work.next(), None);
        }
    }
    #[test]
    fn opacity_preserves_channels() {
        assert_eq!(
            opaque_rgba(&[0, 75, 216, 253, 127, 1]),
            [0, 75, 216, 255, 253, 127, 1, 255]
        );
        assert!(opaque_rgba(&[]).is_empty());
    }
}
