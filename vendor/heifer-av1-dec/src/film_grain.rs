//! Film grain synthesis (§7.18.3), applied to the picture of a shown frame.
//!
//! The specification builds a noise image for the whole frame before blending it in. This makes
//! its rows one at a time, in stripes of 32 luma rows that threads share: the chroma of a stripe
//! reads only the luma rows of that stripe, which are blended last. The rows that overlap the
//! stripe above come from its random numbers, not from its samples.

use crate::chunks::InChunks;
use crate::frame::FilmGrain;
use crate::predict::Sample;
use crate::spec_tables::GAUSSIAN_SEQUENCE;

/// `RandomRegister` and the random number process (§7.18.3.2).
struct Random(u16);

impl Random {
    fn next(&mut self, bits: u32) -> usize {
        let r = self.0;
        let bit = (r ^ (r >> 1) ^ (r >> 3) ^ (r >> 12)) & 1;
        self.0 = (r >> 1) | (bit << 15);
        usize::from((self.0 >> (16 - bits)) & ((1 << bits) - 1))
    }
}

fn round2(x: i32, n: u32) -> i32 {
    if n == 0 { x } else { (x + (1 << (n - 1))) >> n }
}

/// A grain template (`LumaGrain`, `CbGrain` or `CrGrain`), row-major.
struct Grain {
    width: usize,
    samples: Vec<i16>,
}

/// The noise of a plane (`noiseStripe`, §7.18.3.5), made row by row.
struct Noise<'a> {
    template: &'a Grain,
    /// Whether the plane is subsampled, by columns and by rows.
    sub: (usize, usize),
    /// Blocks and stripes overlap.
    overlap: bool,
    min: i32,
    max: i32,
}

impl Noise<'_> {
    /// Row `i` of the stripe whose blocks have the random numbers `blocks`, without the overlap
    /// with the stripe above.
    fn stripe_row(&self, blocks: &[u8], i: usize, out: &mut [i16]) {
        match self.sub.0 {
            0 => self.stripe_row_of::<32, 2>(blocks, i, out),
            _ => self.stripe_row_of::<16, 1>(blocks, i, out),
        }
    }

    /// [`Self::stripe_row`] for blocks of `W` samples, where `T` samples overlap.
    #[inline(never)]
    fn stripe_row_of<const W: usize, const T: usize>(
        &self,
        blocks: &[u8],
        i: usize,
        out: &mut [i16],
    ) {
        let (sx, sy) = self.sub;
        let offset = |v: u8, sub: usize| {
            let v = usize::from(v);
            if sub == 1 { 6 + v } else { 9 + 2 * v }
        };
        // Every row that a block can start from.
        let rows = &self.template.samples[i * self.template.width..];
        let block = |rand: u8| {
            let start = offset(rand & 15, sy) * self.template.width + offset(rand >> 4, sx);
            let row = rows[start..][..W + T].split_first_chunk::<W>();
            row.expect("a row of a block")
        };
        // The samples of the previous block past its width, blended with the first ones.
        let mut tail: Option<&[i16]> = None;
        let (whole, last) = out.in_chunks_mut::<W>();
        for (out, &rand) in whole.iter_mut().zip(blocks) {
            let (row, next) = block(rand);
            *out = *row;
            if let Some(tail) = tail.filter(|_| self.overlap) {
                for j in 0..T {
                    out[j] = self.overlapped(tail[j], out[j], sx, j);
                }
            }
            tail = Some(next);
        }
        if let (Some(&rand), false) = (blocks.get(whole.len()), last.is_empty()) {
            last.copy_from_slice(&block(rand).0[..last.len()]);
            if let Some(tail) = tail.filter(|_| self.overlap) {
                for (j, (out, &old)) in last.iter_mut().zip(tail).enumerate() {
                    *out = self.overlapped(old, *out, sx, j);
                }
            }
        }
    }

    /// Sample `at` after the start of a block or stripe, where the previous one has `old`.
    #[inline(always)]
    fn overlapped(&self, old: i16, new: i16, sub: usize, at: usize) -> i16 {
        let (a, b) = match (sub, at) {
            (1, _) => (23, 22),
            (_, 0) => (27, 17),
            _ => (17, 27),
        };
        let v = round2(i32::from(old) * a + i32::from(new) * b, 5);
        v.max(self.min).min(self.max) as i16
    }

    /// Row `i` of the noise image in a stripe. `above` are the blocks of the stripe above.
    fn row(&self, blocks: &[u8], above: Option<&[u8]>, i: usize, out: &mut [i16], old: &mut [i16]) {
        self.stripe_row(blocks, i, out);
        let sub = self.sub.1;
        if let Some(above) = above.filter(|_| self.overlap && i < 2 - sub) {
            self.stripe_row(above, i + (32 >> sub), old);
            for (out, &old) in out.iter_mut().zip(&*old) {
                *out = self.overlapped(old, *out, sub, i);
            }
        }
    }
}

/// The random numbers of the blocks of a stripe.
fn stripe_blocks(seed: u16, stripe: usize, count: usize) -> Vec<u8> {
    let mut random = Random(seed);
    random.0 ^= ((((stripe * 37 + 178) & 255) << 8) | ((stripe * 173 + 105) & 255)) as u16;
    (0..count).map(|_| random.next(8) as u8).collect()
}

/// `lut` of every value of `index`. Groups of 4 values are written at once: loads and stores are
/// what a table costs.
#[inline(never)]
fn scale_row<S: Sample>(scaling: &mut [u8], index: &[S], lut: &[u8; 4096]) {
    let at = |v: S| lut[usize::from(v.to_u16()) & 4095];
    let (groups, rest) = scaling.in_chunks_mut::<4>();
    let (index, last) = index.in_chunks::<4>();
    for (scales, index) in groups.iter_mut().zip(index) {
        let mut group = 0;
        for (i, v) in index.iter().enumerate() {
            group |= u32::from(at(*v)) << (8 * i);
        }
        *scales = group.to_le_bytes();
    }
    for (scale, v) in rest.iter_mut().zip(last) {
        *scale = at(*v);
    }
}

/// Adds to a row its noise, scaled by `scaling` (§7.18.3.5).
#[inline(never)]
fn add_noise<S: Sample>(
    row: &mut [S],
    scaling: &[u8],
    noise: &[i16],
    shift: u32,
    (min, max): (i32, i32),
) {
    let (min, max) = (min as i16, max as i16);
    let row = row.iter_mut().zip(scaling).zip(noise);
    if size_of::<S>() == 1 {
        for ((px, &scale), &noise) in row {
            // The noise has 8 bits: the product fits, but not with what rounds it.
            let noise = ((i16::from(scale).wrapping_mul(noise) >> (shift - 1)) + 1) >> 1;
            *px = S::from_i16((px.to_i16() + noise).max(min).min(max));
        }
        return;
    }
    let round = 1 << (shift - 1);
    for ((px, &scale), &noise) in row {
        let noise = (i32::from(i16::from(scale)) * i32::from(noise) + round) >> shift;
        *px = S::from_i16((px.to_i16() + noise as i16).max(min).min(max));
    }
}

/// Adds film grain to `planes` (§7.18.3.1), on up to `threads` threads. `identity_matrix` is
/// `matrix_coefficients == MC_IDENTITY`, which keeps restricted-range chroma at the luma maximum.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply<S: Sample>(
    width: u32,
    height: u32,
    bit_depth: u8,
    subsampling_x: bool,
    subsampling_y: bool,
    planes: &mut [Vec<S>],
    grain: &FilmGrain,
    identity_matrix: bool,
    threads: usize,
) {
    let bit_depth = u32::from(bit_depth);
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 {
        return;
    }
    let (sub_x, sub_y) = (usize::from(subsampling_x), usize::from(subsampling_y));
    let num_planes = planes.len();
    let center = 128 << (bit_depth - 8);
    let (grain_min, grain_max) = (-center, (256 << (bit_depth - 8)) - 1 - center);
    let templates = generate_grain(
        grain, bit_depth, sub_x, sub_y, num_planes, grain_min, grain_max,
    );
    let luts: Vec<Box<[u8; 4096]>> = (0..num_planes)
        .map(|plane| full_lut(&scaling_lut(grain, plane), bit_depth))
        .collect();
    let (min_value, max_luma, max_chroma) = if grain.clip_to_restricted_range {
        let max_luma = 235 << (bit_depth - 8);
        (
            16 << (bit_depth - 8),
            max_luma,
            if identity_matrix {
                max_luma
            } else {
                240 << (bit_depth - 8)
            },
        )
    } else {
        let max = (256 << (bit_depth - 8)) - 1;
        (0, max, max)
    };
    let pixel_max = (1 << bit_depth) - 1;
    let shift = u32::from(grain.grain_scaling);
    let chroma_w = (w + sub_x) >> sub_x;
    let noise = |plane: usize| Noise {
        template: &templates[plane],
        sub: if plane > 0 { (sub_x, sub_y) } else { (0, 0) },
        overlap: grain.overlap,
        min: grain_min,
        max: grain_max,
    };
    // `cb_mult`, `cb_luma_mult` and `cb_offset`, for the chroma planes with noise.
    let from_luma = grain.chroma_scaling_from_luma;
    let mults = [
        (from_luma || !grain.cb_points.is_empty()).then_some(grain.cb_mult),
        (from_luma || !grain.cr_points.is_empty()).then_some(grain.cr_mult),
    ];

    // Each stripe of 32 luma rows, with its rows of each plane, stands on its own.
    let mut rows: Vec<_> = planes
        .iter_mut()
        .enumerate()
        .map(|(plane, samples)| {
            let (w, sy) = if plane > 0 { (chroma_w, sub_y) } else { (w, 0) };
            samples.chunks_mut(w * (32 >> sy))
        })
        .collect();
    let stripes: Vec<(usize, Vec<&mut [S]>)> = (0..h.div_ceil(32))
        .map(|stripe| (stripe, rows.iter_mut().filter_map(Iterator::next).collect()))
        .collect();
    crate::decode::filter::run(stripes, threads, |(stripe, mut planes)| {
        let blocks = |stripe| stripe_blocks(grain.grain_seed, stripe, w.div_ceil(32));
        let above = (stripe > 0 && grain.overlap).then(|| blocks(stripe - 1));
        let (blocks, above) = (blocks(stripe), above.as_deref());
        let (mut noise_row, mut old) = (vec![0i16; w], vec![0i16; w]);
        let mut scaling = vec![0u8; w];
        let (luma, chroma) = planes.split_at_mut(1);
        let luma = &mut *luma[0];
        // Chroma first: it is scaled by the luma samples before their own noise.
        let mut index = vec![0u16; chroma_w];
        for (plane, (samples, mult)) in chroma.iter_mut().zip(mults).enumerate() {
            let Some((mult, luma_mult, offset)) = mult else {
                continue;
            };
            let (mult, luma_mult) = (i32::from(mult) - 128, i32::from(luma_mult) - 128);
            let offset = (i32::from(offset) - 256) << (bit_depth - 8);
            let noise = noise(plane + 1);
            let lut: &[u8; 4096] = &luts[plane + 1];
            let (noise_row, scaling) = (&mut noise_row[..chroma_w], &mut scaling[..chroma_w]);
            for (i, row) in samples.chunks_exact_mut(chroma_w).enumerate() {
                let luma = &luma[(i << sub_y) * w..][..w];
                if sub_x == 1 {
                    let pairs = luma.chunks_exact(2);
                    for (index, pair) in index.iter_mut().zip(pairs) {
                        *index = (pair[0].to_u16() + pair[1].to_u16() + 1) >> 1;
                    }
                    if w % 2 == 1 {
                        index[chroma_w - 1] = luma[w - 1].to_u16();
                    }
                } else {
                    for (index, v) in index.iter_mut().zip(luma) {
                        *index = v.to_u16();
                    }
                }
                if !from_luma {
                    mix_chroma(&mut index, row, (luma_mult, mult, offset), pixel_max);
                }
                scale_row(scaling, &index, lut);
                noise.row(&blocks, above, i, noise_row, &mut old[..chroma_w]);
                add_noise(row, scaling, noise_row, shift, (min_value, max_chroma));
            }
        }
        if !grain.y_points.is_empty() {
            let noise = noise(0);
            let lut: &[u8; 4096] = &luts[0];
            for (i, row) in luma.chunks_exact_mut(w).enumerate() {
                scale_row(&mut scaling, row, lut);
                noise.row(&blocks, above, i, &mut noise_row, &mut old);
                add_noise(row, &scaling, &noise_row, shift, (min_value, max_luma));
            }
        }
    });
}

/// The indices of the scaling of a chroma row, from the luma ones in `index`.
#[inline(never)]
fn mix_chroma<S: Sample>(
    index: &mut [u16],
    row: &[S],
    (luma_mult, mult, offset): (i32, i32, i32),
    pixel_max: i32,
) {
    for (index, v) in index.iter_mut().zip(row) {
        let combined = i32::from(*index) * luma_mult + v.to_i32() * mult;
        // `clamp` checks its bounds each time, which keeps the loop from being vectorized.
        *index = ((combined >> 6) + offset).max(0).min(pixel_max) as u16;
    }
}

/// `scale_lut()` of every sample value, in as many entries as 12 bits need: an index needs no
/// check.
fn full_lut(lut: &[i32; 256], bit_depth: u32) -> Box<[u8; 4096]> {
    let shift = bit_depth - 8;
    let mut full = Box::new([0; 4096]);
    for (index, out) in full[..1 << bit_depth].iter_mut().enumerate() {
        let (x, rem) = (index >> shift, (index & ((1 << shift) - 1)) as i32);
        let next = lut[(x + 1).min(255)];
        *out = (lut[x] + round2((next - lut[x]) * rem, shift)) as u8;
    }
    full
}

/// The auto-regressive filter of the generate grain process, over a row of a template: the `lag`
/// rows above `y` and the samples on the left. `extra` is added to each sum first.
fn auto_regression(
    grain: &mut Grain,
    y: usize,
    lag: usize,
    coeffs: &[i32],
    extra: &[i32],
    shift: u32,
    (min, max): (i32, i32),
) {
    let width = grain.width;
    let (above, row) = grain.samples.split_at_mut(y * width);
    let mut sums = [0i32; 82];
    let sums = &mut sums[..width - 6];
    sums.copy_from_slice(&extra[..width - 6]);
    let (from_above, on_left) = coeffs.split_at(lag * (2 * lag + 1));
    for (i, &c) in from_above.iter().enumerate() {
        let (dy, dx) = (lag - i / (2 * lag + 1), i % (2 * lag + 1));
        let from = &above[(y - dy) * width + 3 + dx - lag..][..width - 6];
        for (sum, &v) in sums.iter_mut().zip(from) {
            *sum += i32::from(v) * c;
        }
    }
    for (x, &sum) in sums.iter().enumerate() {
        let left = &row[x + 3 - lag..x + 3];
        let left: i32 = left
            .iter()
            .zip(on_left)
            .map(|(&v, c)| i32::from(v) * c)
            .sum();
        let v = i32::from(row[x + 3]) + round2(sum + left, shift);
        row[x + 3] = v.clamp(min, max) as i16;
    }
}

/// The generate grain process (§7.18.3.3): white noise shaped by the auto-regressive filter.
fn generate_grain(
    grain: &FilmGrain,
    bit_depth: u32,
    sub_x: usize,
    sub_y: usize,
    num_planes: usize,
    grain_min: i32,
    grain_max: i32,
) -> Vec<Grain> {
    let noise_shift = 12 - bit_depth + u32::from(grain.grain_scale_shift);
    let ar_shift = u32::from(grain.ar_coeff_shift);
    let lag = usize::from(grain.ar_coeff_lag);
    let range = (grain_min, grain_max);
    // Coefficients the bitstream does not send belong to templates that are never read.
    let taps = 2 * lag * (lag + 1);
    let coeffs = |coeffs: &[i8]| -> Vec<i32> {
        (0..=taps)
            .map(|i| coeffs.get(i).map_or(0, |&c| i32::from(c)))
            .collect()
    };
    let white = |seed: u16, width: usize, height: usize, enabled: bool| {
        let mut random = Random(seed);
        Grain {
            width,
            samples: if enabled {
                (0..width * height)
                    .map(|_| {
                        let v = i32::from(GAUSSIAN_SEQUENCE[random.next(11)]);
                        round2(v, noise_shift) as i16
                    })
                    .collect()
            } else {
                vec![0; width * height]
            },
        }
    };

    let has_luma = !grain.y_points.is_empty();
    let mut luma = white(grain.grain_seed, 82, 73, has_luma);
    if has_luma {
        let coeffs = coeffs(&grain.ar_coeffs_y);
        for y in 3..73 {
            auto_regression(
                &mut luma,
                y,
                lag,
                &coeffs[..taps],
                &[0; 82],
                ar_shift,
                range,
            );
        }
    }
    let mut templates = vec![luma];
    if num_planes == 1 {
        return templates;
    }

    let (chroma_w, chroma_h) = (
        if sub_x == 1 { 44 } else { 82 },
        if sub_y == 1 { 38 } else { 73 },
    );
    for (points, seed, ar_coeffs) in [
        (&grain.cb_points, 0xb524, &grain.ar_coeffs_cb),
        (&grain.cr_points, 0x49d8, &grain.ar_coeffs_cr),
    ] {
        let enabled = !points.is_empty() || grain.chroma_scaling_from_luma;
        let mut chroma = white(grain.grain_seed ^ seed, chroma_w, chroma_h, enabled);
        // Without points, the plane has no noise: its template is not read.
        if enabled {
            let coeffs = coeffs(ar_coeffs);
            let luma = &templates[0];
            let mut from_luma = [0i32; 82];
            for y in 3..chroma_h {
                if has_luma {
                    let luma_y = ((y - 3) << sub_y) + 3;
                    for (x, out) in from_luma[..chroma_w - 6].iter_mut().enumerate() {
                        let mut sum = 0;
                        for i in 0..=sub_y {
                            for j in 0..=sub_x {
                                let at = (luma_y + i) * luma.width + (x << sub_x) + 3 + j;
                                sum += i32::from(luma.samples[at]);
                            }
                        }
                        *out = round2(sum, (sub_x + sub_y) as u32) * coeffs[taps];
                    }
                }
                let extra = &from_luma;
                auto_regression(&mut chroma, y, lag, &coeffs[..taps], extra, ar_shift, range);
            }
        }
        templates.push(chroma);
    }
    templates
}

/// `ScalingLut[plane]` (§7.18.3.4): the piecewise linear scaling function of the plane's points.
fn scaling_lut(grain: &FilmGrain, plane: usize) -> [i32; 256] {
    let points = if plane == 0 || grain.chroma_scaling_from_luma {
        &grain.y_points
    } else if plane == 1 {
        &grain.cb_points
    } else {
        &grain.cr_points
    };
    let mut lut = [0; 256];
    let (Some(&(first_x, first_y)), Some(&(last_x, last_y))) = (points.first(), points.last())
    else {
        return lut;
    };
    lut[..usize::from(first_x)].fill(i32::from(first_y));
    for pair in points.windows(2) {
        let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
        let delta_x = i64::from(x1 - x0);
        let delta = (i64::from(y1) - i64::from(y0)) * ((65536 + (delta_x >> 1)) / delta_x);
        for x in 0..delta_x {
            lut[usize::from(x0) + x as usize] = i32::from(y0) + ((x * delta + 32768) >> 16) as i32;
        }
    }
    lut[usize::from(last_x)..].fill(i32::from(last_y));
    lut
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_numbers_follow_the_specified_register() {
        // r = 1: bit = 1, r becomes 0x8000, and the top 8 bits are 0x80.
        let mut random = Random(1);
        assert_eq!(random.next(8), 0x80);
        assert_eq!(random.0, 0x8000);
        // r = 0x8000: bit = 0 (bit 12 is 0), r becomes 0x4000.
        assert_eq!(random.next(11), 0x4000 >> 5);
    }

    fn grain() -> FilmGrain {
        FilmGrain {
            grain_seed: 4321,
            y_points: vec![(16, 40), (32, 80)],
            chroma_scaling_from_luma: false,
            cb_points: Vec::new(),
            cr_points: Vec::new(),
            grain_scaling: 8,
            ar_coeff_lag: 0,
            ar_coeffs_y: Vec::new(),
            ar_coeffs_cb: Vec::new(),
            ar_coeffs_cr: Vec::new(),
            ar_coeff_shift: 6,
            grain_scale_shift: 0,
            cb_mult: (0, 0, 0),
            cr_mult: (0, 0, 0),
            overlap: false,
            clip_to_restricted_range: false,
        }
    }

    #[test]
    fn scaling_lut_interpolates_between_points() {
        let grain = grain();
        let lut = scaling_lut(&grain, 0);
        assert_eq!(lut[0], 40);
        assert_eq!(lut[16], 40);
        assert_eq!(lut[24], 60);
        assert_eq!(lut[32], 80);
        assert_eq!(lut[255], 80);
        assert_eq!(
            scaling_lut(&grain, 1),
            [0; 256],
            "no Cb points: no Cb noise"
        );
    }

    /// Restricted-range chroma is clipped at 240, or at the luma maximum (235) when the matrix is
    /// the identity. No aomenc test vector puts chroma noise in that band, so it is checked here.
    #[test]
    fn restricted_range_clips_chroma_at_240_or_235_for_identity() {
        use crate::Picture;
        let grain = FilmGrain {
            y_points: Vec::new(),
            cb_points: vec![(0, 255), (255, 255)],
            cb_mult: (128, 128, 256), // merged = orig
            clip_to_restricted_range: true,
            ..grain()
        };
        let picture = Picture {
            width: 64,
            height: 64,
            bit_depth: 8,
            subsampling_x: false,
            subsampling_y: false,
            planes: vec![vec![128; 64 * 64], vec![236; 64 * 64], vec![128; 64 * 64]],
        };
        let max_cb = |identity| {
            let mut picture = picture.clone();
            apply(
                picture.width,
                picture.height,
                picture.bit_depth,
                picture.subsampling_x,
                picture.subsampling_y,
                &mut picture.planes,
                &grain,
                identity,
                2,
            );
            assert_eq!(
                picture.planes[2],
                vec![128; 64 * 64],
                "no Cr points: Cr untouched"
            );
            assert_eq!(
                picture.planes[0],
                vec![128; 64 * 64],
                "no luma points: luma untouched"
            );
            *picture.planes[1].iter().max().unwrap()
        };
        assert_eq!(max_cb(false), 240);
        assert_eq!(max_cb(true), 235);
    }
}
