//! A fast resampler for whole pages.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
//!
//! Lanczos in floating point is the right filter for a cover, which is small
//! and has lettering to keep. It is far too slow for a comic page of several
//! megapixels on a Kobo: it took about three times as long as decoding the
//! JPEG. This is a separable tent filter in fixed point, a few times quicker
//! and as good as it needs to be for a page that is shrunk by less than two.

/// Weights sum to this, so a pass is a multiply-add per tap and one shift.
const ONE: u32 = 1 << 16;

/// For each output sample, the first input it reads and its weights.
struct Taps {
    start: Vec<usize>,
    from: Vec<usize>,
    weights: Vec<u32>,
}

impl Taps {
    fn new(source: usize, target: usize) -> Self {
        let scale = source as f64 / target as f64;
        let support = scale.max(1.0);
        let (mut start, mut from, mut weights) = (Vec::new(), vec![0], Vec::new());
        for out in 0..target {
            let centre = (out as f64 + 0.5) * scale;
            let first = ((centre - support).floor().max(0.0)) as usize;
            let last = (((centre + support).ceil()) as usize).min(source);
            let raw: Vec<f64> = (first..last)
                .map(|at| (1.0 - ((at as f64 + 0.5 - centre).abs() / support)).max(0.0))
                .collect();
            let total: f64 = raw.iter().sum::<f64>().max(f64::EPSILON);
            let mut fixed: Vec<u32> = raw
                .iter()
                .map(|w| (w / total * f64::from(ONE)).round() as u32)
                .collect();
            // Rounding must not change the brightness of a flat area.
            let sum: u32 = fixed.iter().sum();
            if let Some(biggest) = fixed.iter_mut().max() {
                *biggest = (*biggest + ONE).saturating_sub(sum);
            }
            start.push(first);
            weights.extend(fixed);
            from.push(weights.len());
        }
        Self {
            start,
            from,
            weights,
        }
    }

    fn of(&self, out: usize) -> (usize, &[u32]) {
        (
            self.start[out],
            &self.weights[self.from[out]..self.from[out + 1]],
        )
    }
}

/// `source` is `width` by `height` samples of `channels` bytes; the result is
/// `to_width` by `to_height` of the same.
///
/// One thread, deliberately: Cobalt's sandbox refuses `clone`, so an
/// application cannot start a thread, and a resampler that waits for helpers
/// that were never started waits forever. It froze the comic reader.
pub(crate) fn resize(
    source: &[u8],
    (width, height): (usize, usize),
    (to_width, to_height): (usize, usize),
    channels: usize,
) -> Vec<u8> {
    let across = Taps::new(width, to_width);
    let down = Taps::new(height, to_height);
    // Rows across first: it makes the picture narrow before the pass that
    // reads every row of it again.
    let stride = to_width * channels;
    let mut narrow = vec![0_u8; height * stride];
    for (row, line) in narrow.chunks_mut(stride).enumerate() {
        let input = &source[row * width * channels..][..width * channels];
        for x in 0..to_width {
            let (first, weights) = across.of(x);
            for c in 0..channels {
                let mut sum = ONE / 2;
                for (k, w) in weights.iter().enumerate() {
                    sum += w * u32::from(input[(first + k) * channels + c]);
                }
                line[x * channels + c] = (sum >> 16) as u8;
            }
        }
    }
    let mut out = vec![0_u8; to_height * stride];
    let mut sums = vec![0_u32; stride];
    for (row, line) in out.chunks_mut(stride).enumerate() {
        let (first, weights) = down.of(row);
        sums.fill(ONE / 2);
        for (k, w) in weights.iter().enumerate() {
            let input = &narrow[(first + k) * stride..][..stride];
            for (sum, byte) in sums.iter_mut().zip(input) {
                *sum += w * u32::from(*byte);
            }
        }
        for (byte, sum) in line.iter_mut().zip(&sums) {
            *byte = (sum >> 16) as u8;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::resize;

    #[test]
    fn flat_stays_flat_and_the_size_is_the_one_asked_for() {
        for (from, to) in [((40, 30), (25, 19)), ((10, 10), (30, 20)), ((9, 9), (9, 9))] {
            let flat = resize(&vec![200; from.0 * from.1 * 3], from, to, 3);
            assert_eq!(flat.len(), to.0 * to.1 * 3);
            assert!(flat.iter().all(|v| *v == 200), "{from:?} to {to:?}");
        }
    }

    #[test]
    fn an_edge_stays_where_it_was() {
        let mut page = vec![255_u8; 100 * 4];
        for row in page.chunks_mut(100) {
            row[..50].fill(0);
        }
        let small = resize(&page, (100, 4), (50, 2), 1);
        assert_eq!((small[0], small[49]), (0, 255));
        assert!(small[24] < 40 && small[26] > 215);
    }
}
