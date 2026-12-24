//! Scaling a picture a row at a time.
//!
//! The same Lanczos filter, the same sums in the same order and so the same
//! bytes as the image library's own scaler. What differs is what it holds:
//! the library scales the whole picture down first and across second, keeping
//! four floating point numbers for every pixel in between, which for a comic
//! page is over fifty megabytes on a reader with five hundred. A finished row
//! only ever needs the one row it is made from, so that is all this keeps.

/// Which part of the scaled picture is wanted.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Window {
    pub left: u32,
    pub top: u32,
    pub width: u32,
    pub height: u32,
}

/// The pixels of the source one scaled pixel is made from.
struct Reach {
    from: usize,
    weights: std::ops::Range<usize>,
}

/// How far the filter looks to either side, in source pixels at full size.
const SUPPORT: f32 = 3.0;

fn lanczos(x: f32) -> f32 {
    let sinc = |t: f32| {
        let a = t * std::f32::consts::PI;
        if t == 0.0 {
            1.0
        } else {
            a.sin() / a
        }
    };
    if x.abs() < SUPPORT {
        sinc(x) * sinc(x / SUPPORT)
    } else {
        0.0
    }
}

/// What each of `wanted` scaled pixels is made from along one axis.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn reaches(source: u32, scaled: u32, wanted: std::ops::Range<u32>) -> (Vec<Reach>, Vec<f32>) {
    let ratio = source as f32 / scaled as f32;
    let spread = if ratio < 1.0 { 1.0 } else { ratio };
    let support = SUPPORT * spread;
    let mut reaches = Vec::with_capacity(wanted.len());
    let mut weights: Vec<f32> = Vec::new();
    for at in wanted {
        let centre = (at as f32 + 0.5) * ratio;
        let from = ((centre - support).floor() as i64).clamp(0, i64::from(source) - 1);
        let to = ((centre + support).ceil() as i64).clamp(from + 1, i64::from(source));
        let centre = centre - 0.5;
        let first = weights.len();
        let mut sum = 0.0;
        for index in from..to {
            let weight = lanczos((index as f32 - centre) / spread);
            weights.push(weight);
            sum += weight;
        }
        for weight in &mut weights[first..] {
            *weight /= sum;
        }
        reaches.push(Reach {
            from: from as usize,
            weights: first..weights.len(),
        });
    }
    (reaches, weights)
}

/// Scales `source`, `CHANNELS` bytes to a pixel, to `scaled` and returns the
/// part of it inside `window`.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(crate) fn resample<const CHANNELS: usize>(
    source: &[u8],
    (width, height): (u32, u32),
    (scaled_width, scaled_height): (u32, u32),
    window: Window,
) -> Vec<u8> {
    let pixels = window.width as usize * window.height as usize;
    if width == 0 || height == 0 || scaled_width == 0 || scaled_height == 0 {
        return vec![0; pixels * CHANNELS];
    }
    let row_length = width as usize * CHANNELS;
    let mut out = Vec::with_capacity(pixels * CHANNELS);
    if (width, height) == (scaled_width, scaled_height) {
        let left = window.left as usize * CHANNELS;
        for row in source
            .chunks_exact(row_length)
            .skip(window.top as usize)
            .take(window.height as usize)
        {
            out.extend_from_slice(&row[left..left + window.width as usize * CHANNELS]);
        }
        return out;
    }
    let (down, down_weights) = reaches(
        height,
        scaled_height,
        window.top..window.top + window.height,
    );
    let (across, across_weights) =
        reaches(width, scaled_width, window.left..window.left + window.width);
    let mut between = vec![0.0_f32; row_length];
    for reach in &down {
        between.fill(0.0);
        let rows = source.chunks_exact(row_length).skip(reach.from);
        for (row, &weight) in rows.zip(&down_weights[reach.weights.clone()]) {
            for (sum, &value) in between.iter_mut().zip(row) {
                *sum += f32::from(value) * weight;
            }
        }
        for reach in &across {
            let mut sums = [0.0_f32; CHANNELS];
            let from = between[reach.from * CHANNELS..].chunks_exact(CHANNELS);
            for (pixel, &weight) in from.zip(&across_weights[reach.weights.clone()]) {
                for (sum, &value) in sums.iter_mut().zip(pixel) {
                    *sum += value * weight;
                }
            }
            out.extend(sums.map(|sum| sum.clamp(0.0, 255.0).round() as u8));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{resample, Window};
    use image::imageops::{crop_imm, resize, FilterType};

    fn noise(length: usize) -> Vec<u8> {
        let mut state = 0x2545_f491_u32;
        (0..length)
            .map(|at| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                // Hard edges among the noise: the filter overshoots there, and
                // the clamping at both ends is part of what has to match.
                match at / 97 % 3 {
                    0 => 0,
                    1 => 255,
                    _ => state.to_le_bytes()[0],
                }
            })
            .collect()
    }

    #[test]
    fn every_byte_is_the_librarys_own() {
        for (source, scaled) in [
            ((97_u32, 61_u32), (40_u32, 25_u32)),
            ((40, 25), (97, 61)),
            ((200, 31), (33, 90)),
            ((31, 200), (90, 33)),
            ((64, 64), (64, 64)),
            ((64, 64), (64, 20)),
            ((1, 1), (7, 5)),
            ((7, 5), (1, 1)),
            ((3, 200), (2, 111)),
        ] {
            let pixels = source.0 as usize * source.1 as usize;
            let whole = Window {
                left: 0,
                top: 0,
                width: scaled.0,
                height: scaled.1,
            };
            let part = Window {
                left: scaled.0 / 4,
                top: scaled.1 / 3,
                width: scaled.0.div_ceil(2),
                height: scaled.1.div_ceil(2),
            };
            let grey = noise(pixels);
            let colour = noise(pixels * 3);
            let library_grey = resize(
                &image::GrayImage::from_raw(source.0, source.1, grey.clone()).expect("grey"),
                scaled.0,
                scaled.1,
                FilterType::Lanczos3,
            );
            let library_colour = resize(
                &image::RgbImage::from_raw(source.0, source.1, colour.clone()).expect("colour"),
                scaled.0,
                scaled.1,
                FilterType::Lanczos3,
            );
            for at in [whole, part] {
                assert_eq!(
                    resample::<1>(&grey, source, scaled, at),
                    crop_imm(&library_grey, at.left, at.top, at.width, at.height)
                        .to_image()
                        .into_raw(),
                    "grey {source:?} to {scaled:?} at {at:?}"
                );
                assert_eq!(
                    resample::<3>(&colour, source, scaled, at),
                    crop_imm(&library_colour, at.left, at.top, at.width, at.height)
                        .to_image()
                        .into_raw(),
                    "colour {source:?} to {scaled:?} at {at:?}"
                );
            }
        }
    }
}
