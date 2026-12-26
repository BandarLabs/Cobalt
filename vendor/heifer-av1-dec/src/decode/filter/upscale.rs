//! The upscaling process (§7.16), on 16 rows at a time: the position and the coefficients of a sample
//! only depend on its column, so the rows are transposed and each step is on whole columns.

use super::{FILTER_BITS, LINES, Lines, load_square, store_square};
use crate::predict::Sample;

/// Normative 8-tap polyphase filter for AV1 §7.16 horizontal super-resolution upscaling.
const UPSCALING_FILTER: [[i16; 8]; 64] = [
    [0, 0, 0, 128, 0, 0, 0, 0],
    [0, 0, -1, 128, 2, -1, 0, 0],
    [0, 1, -3, 127, 4, -2, 1, 0],
    [0, 1, -4, 127, 6, -3, 1, 0],
    [0, 2, -6, 126, 8, -3, 1, 0],
    [0, 2, -7, 125, 11, -4, 1, 0],
    [-1, 2, -8, 125, 13, -5, 2, 0],
    [-1, 3, -9, 124, 15, -6, 2, 0],
    [-1, 3, -10, 123, 18, -6, 2, -1],
    [-1, 3, -11, 122, 20, -7, 3, -1],
    [-1, 4, -12, 121, 22, -8, 3, -1],
    [-1, 4, -13, 120, 25, -9, 3, -1],
    [-1, 4, -14, 118, 28, -9, 3, -1],
    [-1, 4, -15, 117, 30, -10, 4, -1],
    [-1, 5, -16, 116, 32, -11, 4, -1],
    [-1, 5, -16, 114, 35, -12, 4, -1],
    [-1, 5, -17, 112, 38, -12, 4, -1],
    [-1, 5, -18, 111, 40, -13, 5, -1],
    [-1, 5, -18, 109, 43, -14, 5, -1],
    [-1, 6, -19, 107, 45, -14, 5, -1],
    [-1, 6, -19, 105, 48, -15, 5, -1],
    [-1, 6, -19, 103, 51, -16, 5, -1],
    [-1, 6, -20, 101, 53, -16, 6, -1],
    [-1, 6, -20, 99, 56, -17, 6, -1],
    [-1, 6, -20, 97, 58, -17, 6, -1],
    [-1, 6, -20, 95, 61, -18, 6, -1],
    [-2, 7, -20, 93, 64, -18, 6, -2],
    [-2, 7, -20, 91, 66, -19, 6, -1],
    [-2, 7, -20, 88, 69, -19, 6, -1],
    [-2, 7, -20, 86, 71, -19, 6, -1],
    [-2, 7, -20, 84, 74, -20, 7, -2],
    [-2, 7, -20, 81, 76, -20, 7, -1],
    [-2, 7, -20, 79, 79, -20, 7, -2],
    [-1, 7, -20, 76, 81, -20, 7, -2],
    [-2, 7, -20, 74, 84, -20, 7, -2],
    [-1, 6, -19, 71, 86, -20, 7, -2],
    [-1, 6, -19, 69, 88, -20, 7, -2],
    [-1, 6, -19, 66, 91, -20, 7, -2],
    [-2, 6, -18, 64, 93, -20, 7, -2],
    [-1, 6, -18, 61, 95, -20, 6, -1],
    [-1, 6, -17, 58, 97, -20, 6, -1],
    [-1, 6, -17, 56, 99, -20, 6, -1],
    [-1, 6, -16, 53, 101, -20, 6, -1],
    [-1, 5, -16, 51, 103, -19, 6, -1],
    [-1, 5, -15, 48, 105, -19, 6, -1],
    [-1, 5, -14, 45, 107, -19, 6, -1],
    [-1, 5, -14, 43, 109, -18, 5, -1],
    [-1, 5, -13, 40, 111, -18, 5, -1],
    [-1, 4, -12, 38, 112, -17, 5, -1],
    [-1, 4, -12, 35, 114, -16, 5, -1],
    [-1, 4, -11, 32, 116, -16, 5, -1],
    [-1, 4, -10, 30, 117, -15, 4, -1],
    [-1, 3, -9, 28, 118, -14, 4, -1],
    [-1, 3, -9, 25, 120, -13, 4, -1],
    [-1, 3, -8, 22, 121, -12, 4, -1],
    [-1, 3, -7, 20, 122, -11, 3, -1],
    [-1, 2, -6, 18, 123, -10, 3, -1],
    [0, 2, -6, 15, 124, -9, 3, -1],
    [0, 2, -5, 13, 125, -8, 2, -1],
    [0, 1, -4, 11, 125, -7, 2, 0],
    [0, 1, -3, 8, 126, -6, 2, 0],
    [0, 1, -3, 6, 127, -4, 1, 0],
    [0, 1, -2, 4, 127, -3, 1, 0],
    [0, 0, -1, 2, 128, -1, 0, 0],
];

/// Columns repeated before the plane, and after it: more than the filter reads outside, even for the
/// samples that complete the last square.
const PAD: usize = 8;
const PAD_AFTER: usize = LINES + PAD;

/// How the rows of a plane are upscaled.
#[derive(Clone, Copy)]
pub(super) struct Upscaler {
    /// `upscaledPlaneW`.
    pub width: usize,
    /// The samples that exist in a row before upscaling.
    columns: usize,
    /// Position of the first sample and distance between two, in 1/16384 of a sample.
    first: i32,
    step: i32,
    bit_depth: u32,
}

impl Upscaler {
    /// `widths` are those of the plane before and after; its rows have `columns` samples.
    pub fn new(widths: [usize; 2], columns: usize, bit_depth: u32) -> Self {
        let [down, up] = widths.map(|w| w as i64);
        let step = ((down << 14) + up / 2) / up;
        let err = up * step - (down << 14);
        let first = (-((up - down) << 13) + up / 2) / up + (1 << 7) - err / 2;
        // The mask matters from 3346 columns: `err / 2` can then be more than the rest.
        let first = (first & 16383) - 16384;
        Self {
            width: widths[1],
            columns,
            first: first as i32,
            step: step as i32,
            bit_depth,
        }
    }

    /// Upscales `src`, rows of `stride` samples, into `out`, rows of `self.width`.
    pub fn rows<S: Sample>(&self, src: &[S], stride: usize, out: &mut [S]) {
        let mut columns = vec![[0; LINES]; self.columns.next_multiple_of(LINES) + PAD + PAD_AFTER];
        let groups = src.chunks(LINES * stride);
        for (src, out) in groups.zip(out.chunks_mut(LINES * self.width)) {
            self.load(src, stride, &mut columns);
            let whole = src.len() == LINES * stride;
            for x in (0..self.width).step_by(LINES) {
                let mut square = [[S::ZERO; LINES]; LINES];
                let at = self.first + x as i32 * self.step;
                if self.bit_depth == 8 {
                    upscale_8bit(&columns, at, self.step, &mut square);
                } else {
                    upscale_deep(&columns, at, self.step, self.bit_depth, &mut square);
                }
                if whole && x + LINES <= self.width {
                    store_square(&square, &mut out[x..], self.width);
                    continue;
                }
                for (k, row) in out.chunks_mut(self.width).enumerate() {
                    for (out, column) in row[x..].iter_mut().zip(&square) {
                        *out = column[k];
                    }
                }
            }
        }
    }

    /// Transposes up to 16 rows, with the columns outside the plane.
    fn load<S: Sample>(&self, src: &[S], stride: usize, columns: &mut [Lines<i16>]) {
        let mut square = [[S::ZERO; LINES]; LINES];
        for x in (0..self.columns).step_by(LINES) {
            if src.len() == LINES * stride && x + LINES <= stride {
                load_square(&src[x..], stride, &mut square);
            } else {
                for (k, row) in src.chunks(stride).enumerate() {
                    for (column, v) in square.iter_mut().zip(&row[x..]) {
                        column[k] = *v;
                    }
                }
            }
            widen(&square, &mut columns[PAD + x..]);
        }
        let (first, last) = (columns[PAD], columns[PAD + self.columns - 1]);
        columns[..PAD].fill(first);
        columns[PAD + self.columns..].fill(last);
    }
}

fn widen<S: Sample>(from: &[Lines<S>; LINES], to: &mut [Lines<i16>]) {
    for (to, from) in to[..LINES]
        .as_flattened_mut()
        .iter_mut()
        .zip(from.as_flattened())
    {
        *to = from.to_i16();
    }
}

/// The columns that the filter at position `at` reads, and its coefficients.
#[inline(always)]
fn taps(columns: &[Lines<i16>], at: i32) -> (&[Lines<i16>; 8], &[i16; 8]) {
    let first = ((at >> 14) + PAD as i32 - 3) as usize;
    let taps = columns[first..].first_chunk();
    let filter = &UPSCALING_FILTER[(at >> 8 & 63) as usize];
    (taps.expect("columns around the plane"), filter)
}

/// 16 columns from position `at`. The coefficients add up to 128 and their sizes to 216 at most:
/// with 128 less in each sample, sums have 16 bits. That is taken from the sum, which may wrap.
#[inline(never)]
fn upscale_8bit<S: Sample>(
    columns: &[Lines<i16>],
    mut at: i32,
    step: i32,
    out: &mut [Lines<S>; LINES],
) {
    for out in out {
        let (v, f) = taps(columns, at);
        for (l, out) in out.iter_mut().enumerate() {
            let mut sum = (1 << (FILTER_BITS - 1)) - (128 << FILTER_BITS);
            for (v, f) in v.iter().zip(f) {
                sum = v[l].wrapping_mul(*f).wrapping_add(sum);
            }
            *out = S::from_i16(((sum >> FILTER_BITS) + 128).clamp(0, 255));
        }
        at += step;
    }
}

/// [`upscale_8bit`] for the other depths.
#[inline(never)]
fn upscale_deep<S: Sample>(
    columns: &[Lines<i16>],
    mut at: i32,
    step: i32,
    bit_depth: u32,
    out: &mut [Lines<S>; LINES],
) {
    let max = ((1 << bit_depth) - 1) as i16;
    for out in out {
        let (v, f) = taps(columns, at);
        for (l, out) in out.iter_mut().enumerate() {
            let mut sum = 1 << (FILTER_BITS - 1);
            for (v, f) in v.iter().zip(f) {
                sum += i32::from(v[l]) * i32::from(*f);
            }
            // At most 4095 * 172 / 128.
            *out = S::from_i16(((sum >> FILTER_BITS) as i16).max(0).min(max));
        }
        at += step;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The loops of §7.16.
    fn plain(src: &[u16], [down, up]: [i64; 2], columns: i64, bit_depth: u32) -> Vec<u16> {
        let step = ((down << 14) + up / 2) / up;
        let err = up * step - (down << 14);
        let first = (-((up - down) << 13) + up / 2) / up + (1 << 7) - err / 2;
        let first = (first & 16383) - 16384;
        let sample = |x: i64| {
            let at = first + x * step;
            let filter = UPSCALING_FILTER[(at >> 8 & 63) as usize];
            let taps = (-3..).zip(filter).map(|(k, f)| {
                let x = ((at >> 14) + k).clamp(0, columns - 1);
                i32::from(src[x as usize]) * i32::from(f)
            });
            ((taps.sum::<i32>() + 64) >> 7).clamp(0, (1 << bit_depth) - 1) as u16
        };
        (0..up).map(sample).collect()
    }

    fn check<S: Sample>(up: usize, denom: usize, rows: usize, bit_depth: u32) {
        let down = (up * 8 + denom / 2) / denom;
        let columns = down.next_multiple_of(8);
        let stride = down.next_multiple_of(32);
        let mut seed = (up * denom + rows) as u32;
        let samples: Vec<u16> = (0..stride * rows)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let max = (1 << bit_depth) - 1;
                // Runs of the two extremes give the largest sums.
                match seed >> 29 {
                    0..=2 => 0,
                    3..=5 => max,
                    _ => (seed >> 8) as u16 & max,
                }
            })
            .collect();
        let src: Vec<S> = samples.iter().map(|&v| S::from_u16(v)).collect();
        let mut out = vec![S::ZERO; rows * up];
        Upscaler::new([down, up], columns, bit_depth).rows(&src, stride, &mut out);
        for (src, out) in samples.chunks(stride).zip(out.chunks(up)) {
            let out: Vec<u16> = out.iter().map(|v| v.to_u16()).collect();
            let widths = [down as i64, up as i64];
            assert_eq!(
                out,
                plain(src, widths, columns as i64, bit_depth),
                "{up} {denom}"
            );
        }
    }

    #[test]
    fn upscaling_matches_the_specification() {
        for denom in 9..=16 {
            for (up, rows) in [(1, 1), (9, 16), (17, 3), (100, 17), (333, 64), (640, 0)] {
                check::<u8>(up, denom, rows, 8);
                check::<u16>(up, denom, rows, 10);
                check::<u16>(up, denom, rows, 12);
            }
        }
    }

    /// The start position before its mask is positive for the first three and under -16384 for the
    /// last one.
    #[test]
    fn wide_planes_start_in_the_sample_before_the_first() {
        for (up, denom) in [(3488, 9), (4016, 9), (8048, 10), (65536, 13)] {
            check::<u8>(up, denom, 1, 8);
            check::<u16>(up, denom, 1, 10);
        }
    }

    #[test]
    fn sums_have_16_bits() {
        for filter in UPSCALING_FILTER {
            assert_eq!(filter.iter().sum::<i16>(), 128);
            assert!(filter.iter().map(|f| f.abs()).sum::<i16>() <= 216);
        }
    }
}
