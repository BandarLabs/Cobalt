//! Pixels that are painted on, and the ways paint gets there.
//!
//! A panel of greys is painted in greys from the start. How much of each
//! color goes into a grey is the same everywhere, so mixing colors and then
//! making a grey gives what mixing greys does, at a third of the cost.

use super::area::Area;
use super::cover::{of, Spans};
use crate::scene::Color;
use std::rc::Rc;

/// How bright a color is on the panel. The three weights are out of 256.
pub fn grey(r: u8, g: u8, b: u8) -> u8 {
    ((u32::from(r) * 77 + u32::from(g) * 150 + u32::from(b) * 29 + 128) >> 8) as u8
}
/// The color of a pixel: one number for a grey, three for a color.
pub fn tone<const N: usize>(rgb: [u8; 3]) -> [u8; N] {
    if N == 1 {
        [grey(rgb[0], rgb[1], rgb[2]); N]
    } else {
        std::array::from_fn(|i| rgb[i])
    }
}
/// How bright such a color is.
pub fn light<const N: usize>(c: [u8; N]) -> u8 {
    if N == 1 {
        c[0]
    } else {
        grey(c[0], c[1], c[2])
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ink<const N: usize> {
    pub color: [u8; N],
    pub alpha: u8,
}
impl<const N: usize> From<Color> for Ink<N> {
    fn from(c: Color) -> Self {
        let [r, g, b, alpha] = c.0;
        Ink {
            color: tone([r, g, b]),
            alpha,
        }
    }
}

/// So many bytes may be in all layers that are open at once. A page may put
/// any number of them inside of each other. These are five as large as the
/// screen of a reader in greys.
pub const ROOM: usize = 16 << 20;

/// How much paint goes to each pixel of a row, 255 being all.
#[derive(Clone, Copy)]
pub enum Amount<'a> {
    Even(u8),
    Each(&'a [u8]),
}
#[derive(Clone, Copy)]
pub enum Paint<'a, const N: usize> {
    Even(Ink<N>),
    /// Colors that are multiplied with their alpha already. Without any alpha
    /// they cover all that is behind.
    Each(&'a [[u8; N]], Option<&'a [u8]>),
}

/// Where paint can go.
#[derive(Clone, Debug)]
pub struct Clip {
    pub area: Area,
    /// The same if all of the window is painted. What takes its pixels from
    /// others around them is made for this, so that a part of a window looks as
    /// it does in the whole.
    pub all: Area,
    pub shapes: Vec<Rc<Spans>>,
}

/// `a` where nothing covers it and `b` where all is covered.
#[inline]
fn mix(a: u8, b: u8, amount: u8) -> u8 {
    let t = u16::from(a) * u16::from(255 - amount) + u16::from(b) * u16::from(amount) + 128;
    ((t + (t >> 8)) >> 8) as u8
}

/// The pixels of an area. Colors are multiplied with the alpha where there is
/// one.
pub struct Surface<const N: usize> {
    pub area: Area,
    pub color: Vec<[u8; N]>,
    pub alpha: Option<Vec<u8>>,
    /// All that was painted since it was made is within this.
    pub laid: Area,
    /// How many pixels were painted since then, over each other or not.
    pub work: u64,
    row: Vec<u8>,
}
impl<const N: usize> Surface<N> {
    pub fn filled(area: Area, color: [u8; N]) -> Self {
        // Zeros come from the system as they are, and single bytes are written
        // many at a time. A page is mostly paper, so this is worth it.
        let mut all = vec![[0; N]; area.pixels()];
        if color.iter().any(|c| *c != 0) {
            solid(&mut all, color);
        }
        Surface {
            area,
            color: all,
            alpha: None,
            laid: Area::default(),
            work: 0,
            row: Vec::new(),
        }
    }
    /// One that is seen through where nothing is painted.
    pub fn clear(area: Area) -> Self {
        Surface {
            alpha: Some(vec![0; area.pixels()]),
            ..Surface::filled(area, [0; N])
        }
    }
    /// How many bytes one of an area takes.
    pub fn bytes(area: &Area) -> usize {
        area.pixels().saturating_mul(N + 1)
    }
    pub fn at(&self, x: i32, y: i32) -> usize {
        (y - self.area.top) as usize * self.area.width() + (x - self.area.left) as usize
    }
    /// The part that has something on it, going by the pixels themselves. What
    /// was made soft is not only where it was painted, and mostly not all over.
    pub fn covered(&self) -> Area {
        let (Some(alpha), false) = (&self.alpha, self.area.is_empty()) else {
            return self.area;
        };
        let mut out = Area::default();
        for (row, y) in alpha.chunks_exact(self.area.width()).zip(self.area.top..) {
            if is_all(row, 0) {
                continue;
            }
            let first = row.iter().position(|a| *a > 0).unwrap_or(0) as i32;
            let last = row.iter().rposition(|a| *a > 0).unwrap_or(0) as i32;
            let left = self.area.left;
            let one = Area::new(left + first, y, left + last + 1, y + 1);
            out = if out.is_empty() { one } else { out.with(&one) };
        }
        out
    }
    /// How bright a pixel is, with paper behind it.
    pub fn light_at(&self, x: i32, y: i32) -> u8 {
        let at = self.at(x, y);
        let gap = self.alpha.as_ref().map_or(0, |a| 255 - a[at]);
        light(self.color[at]).saturating_add(gap)
    }

    /// Paints `count` pixels of a row from `x` on, as far as the clip lets.
    pub fn lay(
        &mut self,
        clip: &Clip,
        [x, y]: [i32; 2],
        count: i32,
        amount: Amount<'_>,
        paint: Paint<'_, N>,
    ) {
        let area = clip.area.and(&self.area);
        let from = x.max(area.left);
        let to = (x + count).min(area.right);
        if y < area.top || y >= area.bottom || from >= to {
            return;
        }
        if matches!(paint, Paint::Even(ink) if ink.alpha == 0) {
            return;
        }
        let one = Area::new(from, y, to, y + 1);
        self.laid = match self.laid.is_empty() {
            true => one,
            false => self.laid.with(&one),
        };
        // Each shape it is cut to is gone through as well.
        self.work += (to - from + 8) as u64 * (1 + clip.shapes.len() as u64);
        let part = (from - x) as usize..(to - x) as usize;
        let start = self.at(from, y);
        let here = start..start + part.len();
        let paint = match paint {
            Paint::Each(c, a) => Paint::Each(&c[part.clone()], a.map(|a| &a[part.clone()])),
            even => even,
        };
        let amount = match amount {
            Amount::Each(a) => Amount::Each(&a[part.clone()]),
            even => even,
        };
        let color = &mut self.color[here.clone()];
        let alpha = self.alpha.as_mut().map(|a| &mut a[here]);
        if clip.shapes.is_empty() {
            return put(color, alpha, amount, paint);
        }
        self.row.clear();
        match amount {
            Amount::Even(v) => self.row.resize(part.len(), v),
            Amount::Each(a) => self.row.extend_from_slice(a),
        }
        for s in &clip.shapes {
            s.cut(y, from, &mut self.row);
        }
        put(color, alpha, Amount::Each(&self.row), paint);
    }
    /// Adds a row of colors to those that are there, and what they cover to
    /// what is covered.
    pub fn add(
        &mut self,
        clip: &Clip,
        [x, y]: [i32; 2],
        amount: u8,
        color: &[[u8; N]],
        through: Option<&[u8]>,
    ) {
        let area = clip.area.and(&self.area);
        let from = x.max(area.left);
        let to = x.saturating_add(color.len() as i32).min(area.right);
        if y < area.top || y >= area.bottom || from >= to {
            return;
        }
        let one = Area::new(from, y, to, y + 1);
        self.laid = match self.laid.is_empty() {
            true => one,
            false => self.laid.with(&one),
        };
        self.work += (to - from + 8) as u64 * (1 + clip.shapes.len() as u64);
        let mut row = vec![amount; (to - from) as usize];
        for s in &clip.shapes {
            s.cut(y, from, &mut row);
        }
        let start = self.at(from, y);
        for (i, much) in row.into_iter().enumerate() {
            let n = i + (from - x) as usize;
            for (p, &c) in self.color[start + i].iter_mut().zip(&color[n]) {
                *p = p.saturating_add(of(c, much));
            }
            if let Some(a) = &mut self.alpha {
                let own = through.map_or(255, |t| t[n]);
                a[start + i] = a[start + i].saturating_add(of(own, much));
            }
        }
    }
    /// Paints an area evenly.
    pub fn fill(&mut self, clip: &Clip, area: Area, ink: Ink<N>) {
        let area = area.and(&clip.area).and(&self.area);
        if ink.alpha == 0 || area.is_empty() {
            return;
        }
        if clip.shapes.is_empty() {
            // The cut and ink are the same on every row. Keep the same
            // work charge as lay, even when one span covers all the rows.
            self.laid = if self.laid.is_empty() {
                area
            } else {
                self.laid.with(&area)
            };
            self.work += (area.width() as u64 + 8) * area.height() as u64;
            let start = self.at(area.left, area.top);
            let stride = self.area.width();
            let (rows, count) = if area.width() == stride {
                (1, area.pixels())
            } else {
                (area.height(), area.width())
            };
            // An opaque rectangle needs no blending. Prepare the RGB
            // pattern once for all its rows, including clipped tiles.
            if ink.alpha == 255 && count >= BLOCK {
                let block = [ink.color; BLOCK];
                let grey = ink.color.iter().all(|c| *c == ink.color[0]);
                for row in 0..rows {
                    let from = start + row * stride;
                    let pixels = &mut self.color[from..from + count];
                    if grey {
                        pixels.as_flattened_mut().fill(ink.color[0]);
                    } else {
                        repeat_block(pixels, &block);
                    }
                    if let Some(a) = &mut self.alpha {
                        a[from..from + count].fill(255);
                    }
                }
                return;
            }
            for row in 0..rows {
                let from = start + row * stride;
                let span = from..from + count;
                let alpha = self.alpha.as_mut().map(|a| &mut a[span.clone()]);
                put(
                    &mut self.color[span],
                    alpha,
                    Amount::Even(255),
                    Paint::Even(ink),
                );
            }
            return;
        }
        for y in area.top..area.bottom {
            let count = area.right - area.left;
            self.lay(
                clip,
                [area.left, y],
                count,
                Amount::Even(255),
                Paint::Even(ink),
            );
        }
    }
    /// Whether there is any use in painting an area.
    pub fn sees(&self, clip: &Clip, area: Area) -> bool {
        !area.and(&clip.area).and(&self.area).is_empty()
    }
}

/// So many pixels are looked at together.
const RUN: usize = 64;
/// Whether all of a run is the same. It is done without stopping early, as the
/// processor then takes many at a time.
pub fn is_all(run: &[u8], v: u8) -> bool {
    run.iter().fold(0, |all, x| all | (x ^ v)) == 0
}
/// An opaque grey needs just one byte repeated. For other colors a
/// three-byte pixel is an awkward width to store one at a time. Copy
/// 32 together so that whole rows can use wide stores.
fn solid<const N: usize>(pixels: &mut [[u8; N]], color: [u8; N]) {
    if color.iter().all(|c| *c == color[0]) {
        pixels.as_flattened_mut().fill(color[0]);
        return;
    }
    if pixels.len() < BLOCK {
        pixels.fill(color);
        return;
    }
    repeat_block(pixels, &[color; BLOCK]);
}

const BLOCK: usize = 32;

// Keep the pattern opaque to the copy loop. With ThinLTO, inlining this
// turned each 96-byte RGB copy back into 96 individual byte stores on arm64.
#[inline(never)]
fn repeat_block<const N: usize>(pixels: &mut [[u8; N]], block: &[[u8; N]; BLOCK]) {
    let mut parts = pixels.chunks_exact_mut(BLOCK);
    for part in &mut parts {
        part.copy_from_slice(block);
    }
    let tail = parts.into_remainder();
    if !tail.is_empty() {
        tail.copy_from_slice(&block[..tail.len()]);
    }
}
/// Paints one color as far as `amount` says. The processor takes many bytes at
/// a time only where all of them are treated alike, whichever color of a pixel
/// they are.
fn tint<const N: usize>(color: &mut [[u8; N]], ink: [u8; N], amount: u8) {
    let ink = [ink; RUN];
    for run in color.chunks_mut(RUN) {
        for (p, &s) in run.as_flattened_mut().iter_mut().zip(ink.as_flattened()) {
            *p = mix(*p, s, amount);
        }
    }
}
/// Lays at most a run of pixels that let something through over others. All
/// that differs from pixel to pixel is written down for each color first, for
/// the same reason as in [`tint`].
fn over<const N: usize>(color: &mut [[u8; N]], from: &[[u8; N]], through: &[u8], amount: &[u8]) {
    let (mut left, mut much) = ([[0; N]; RUN], [[0; N]; RUN]);
    for ((l, m), (&a, &v)) in left
        .iter_mut()
        .zip(&mut much)
        .zip(through.iter().zip(amount))
    {
        (*l, *m) = ([255 - of(a, v); N], [v; N]);
    }
    let how = left.as_flattened().iter().zip(much.as_flattened());
    let colors = color.as_flattened_mut().iter_mut().zip(from.as_flattened());
    for ((p, &s), (&l, &v)) in colors.zip(how) {
        *p = of(*p, l).saturating_add(of(s, v));
    }
}
/// A span with one effective opacity, including flat stretches of masks.
fn even<const N: usize>(
    color: &mut [[u8; N]],
    alpha: Option<&mut [u8]>,
    ink: Ink<N>,
    coverage: u8,
) {
    let v = of(coverage, ink.alpha);
    if v == 255 {
        solid(color, ink.color);
        alpha.into_iter().for_each(|a| a.fill(255));
    } else if v > 0 {
        tint(color, ink.color, v);
        for a in alpha.into_iter().flatten() {
            *a = mix(*a, 255, v);
        }
    }
}

/// For opaque text the glyph mask already gives the effective opacity.
/// Keep the test on the ink outside the loop over its pixels.
fn masked<const N: usize>(
    color: &mut [[u8; N]],
    alpha: Option<&mut [u8]>,
    ink: Ink<N>,
    row: &[u8],
) {
    if ink.alpha == 255 {
        for (p, &v) in color.iter_mut().zip(row) {
            match v {
                0 => continue,
                255 => *p = ink.color,
                _ => *p = std::array::from_fn(|i| mix(p[i], ink.color[i], v)),
            }
        }
        for (a, &v) in alpha.into_iter().flatten().zip(row) {
            *a = mix(*a, 255, v);
        }
    } else {
        for (p, &v) in color.iter_mut().zip(row) {
            if v != 0 {
                let v = of(v, ink.alpha);
                *p = std::array::from_fn(|i| mix(p[i], ink.color[i], v));
            }
        }
        for (a, &v) in alpha.into_iter().flatten().zip(row) {
            *a = mix(*a, 255, of(v, ink.alpha));
        }
    }
}

fn put<const N: usize>(
    color: &mut [[u8; N]],
    alpha: Option<&mut [u8]>,
    amount: Amount<'_>,
    paint: Paint<'_, N>,
) {
    match paint {
        Paint::Even(ink) => match amount {
            Amount::Even(v) => even(color, alpha, ink, v),
            Amount::Each(row) if row.len() < RUN => masked(color, alpha, ink, row),
            Amount::Each(row) => {
                // Clipped backgrounds and box shadows usually have long
                // flat stretches between their edges. Keep short glyphs
                // out of this scan.
                let mut alpha = alpha;
                for (n, part) in row.chunks(RUN).enumerate() {
                    let here = n * RUN..n * RUN + part.len();
                    let a = alpha.as_deref_mut().map(|a| &mut a[here.clone()]);
                    if is_all(part, part[0]) {
                        even(&mut color[here], a, ink, part[0]);
                    } else {
                        masked(&mut color[here], a, ink, part);
                    }
                }
            }
        },
        Paint::Each(from, through) => {
            let much = |i: usize| match amount {
                Amount::Even(v) => v,
                Amount::Each(row) => row[i],
            };
            let Some(through) = through else {
                if let Amount::Even(255) = amount {
                    color.copy_from_slice(from);
                    alpha.into_iter().for_each(|a| a.fill(255));
                    return;
                }
                for (i, (p, s)) in color.iter_mut().zip(from).enumerate() {
                    *p = match much(i) {
                        0 => continue,
                        255 => *s,
                        v => std::array::from_fn(|k| mix(p[k], s[k], v)),
                    };
                }
                for (i, a) in alpha.into_iter().flatten().enumerate() {
                    *a = mix(*a, 255, much(i));
                }
                return;
            };
            // Pictures in layers within layers are laid down once for each of
            // them, and most of their pixels cover all or nothing.
            let mut alpha = alpha;
            for (n, some) in through.chunks(RUN).enumerate() {
                let here = n * RUN..n * RUN + some.len();
                if is_all(some, 0) {
                    continue;
                }
                let is_whole = is_all(some, 255)
                    && match amount {
                        Amount::Even(v) => v == 255,
                        Amount::Each(row) => is_all(&row[here.clone()], 255),
                    };
                if is_whole {
                    color[here.clone()].copy_from_slice(&from[here.clone()]);
                    if let Some(a) = &mut alpha {
                        a[here].fill(255);
                    }
                    continue;
                }
                let even = [match amount {
                    Amount::Even(v) => v,
                    Amount::Each(_) => 0,
                }; RUN];
                let row = match amount {
                    Amount::Even(_) => &even[..some.len()],
                    Amount::Each(row) => &row[here.clone()],
                };
                over(&mut color[here.clone()], &from[here.clone()], some, row);
                for i in here {
                    if let Some(a) = &mut alpha {
                        a[i] = mix(a[i], 255, of(through[i], much(i)));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masked_text_and_flat_runs_match_pixel_blending() {
        fn check<const N: usize>(ink_color: [u8; N]) {
            let mut row: Vec<u8> = (0..=255).collect();
            for v in [0, 255, 113, 1, 254] {
                row.extend([v; RUN]);
            }
            // Exercise a mixed run with just one differing sample.
            row.extend([0; RUN]);
            *row.last_mut().unwrap() = 1;
            row.extend([255; 13]);
            for count in [13, RUN - 1, RUN, RUN + 1, row.len()] {
                let row = &row[..count];
                for opacity in [0, 1, 127, 254, 255] {
                    let ink = Ink {
                        color: ink_color,
                        alpha: opacity,
                    };
                    for layer in [false, true] {
                        let mut color = vec![[31; N]; count];
                        let mut alpha = layer.then(|| vec![151; count]);
                        put(
                            &mut color,
                            alpha.as_deref_mut(),
                            Amount::Each(row),
                            Paint::Even(ink),
                        );
                        for (i, &coverage) in row.iter().enumerate() {
                            let v = of(coverage, opacity);
                            assert_eq!(color[i], ink_color.map(|c| mix(31, c, v)));
                            if let Some(a) = &alpha {
                                assert_eq!(a[i], mix(151, 255, v));
                            }
                        }
                    }
                }
            }
        }
        check([230]);
        check([9, 170, 254]);
    }

    #[test]
    fn opaque_rectangles_match_separate_rows_in_clipped_layers() {
        fn compare<const N: usize>(color: [u8; N]) {
            let all = Area::new(-5, -4, 114, 16);
            for width in [31, 32, 33, 63, 64, 83, 119] {
                let clip = Clip {
                    all,
                    area: Area::new(-5, -2, width - 5, 12),
                    shapes: vec![],
                };
                let mut fast = Surface::clear(all);
                let mut rows = Surface::clear(all);
                let ink = Ink { color, alpha: 255 };
                fast.fill(&clip, all, ink);
                for y in all.top..all.bottom {
                    rows.lay(
                        &clip,
                        [all.left, y],
                        all.right - all.left,
                        Amount::Even(255),
                        Paint::Even(ink),
                    );
                }
                assert_eq!(fast.color, rows.color);
                assert_eq!(fast.alpha, rows.alpha);
                assert_eq!(fast.laid, rows.laid);
                assert_eq!(fast.work, rows.work);
            }
        }
        compare([21]);
        compare([59; 3]);
        compare([10, 49, 210]);
    }

    #[test]
    fn solid_spans_match_single_pixels_including_the_tail() {
        for color in [[33, 45, 67], [55; 3], [0; 3]] {
            for n in (0..=3 * BLOCK).chain([255, 8960]) {
                let mut pixels = vec![[255; 3]; n + 2];
                solid(&mut pixels[1..=n], color);
                assert_eq!(pixels[0], [255; 3]);
                assert_eq!(pixels[n + 1], [255; 3]);
                let whole = Surface::filled(Area::new(0, 0, n as i32, 1), color);
                assert_eq!(whole.color, vec![color; n]);
                assert_eq!(pixels[1..=n], whole.color);
            }
        }
    }
    /// Numbers that come in runs, as the pixels of pictures do.
    fn runs(seed: &mut u32, count: usize) -> Vec<u8> {
        let mut out = Vec::new();
        while out.len() < count {
            let mut next = || {
                *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *seed >> 16
            };
            let (kind, long) = (next() % 3, 1 + next() as usize % 200);
            for _ in 0..long {
                out.push([0, 255, next() as u8][kind as usize]);
            }
        }
        out.truncate(count);
        out
    }
    /// Checks one paint in every way against each pixel mixed by itself.
    fn is_as_each_by_itself<const N: usize>(seed: &mut u32, count: usize, even: Option<u8>) {
        let through = runs(seed, count);
        let row = runs(seed, count);
        let much = |i: usize| even.unwrap_or(row[i]);
        let mut own = || runs(seed, count);
        let own: [Vec<u8>; N] = std::array::from_fn(|_| own());
        // It is multiplied with its alpha already.
        let from: Vec<[u8; N]> = (0..count)
            .map(|i| std::array::from_fn(|k| of(own[k][i], through[i])))
            .collect();
        let alpha = runs(seed, count);
        let color: Vec<[u8; N]> = (0..count)
            .map(|i| std::array::from_fn(|k| alpha[i] / (2 + k as u8)))
            .collect();
        let amount = even.map_or(Amount::Each(&row), Amount::Even);
        let laid = |paint: Paint<'_, N>| {
            let (mut color, mut alpha) = (color.clone(), alpha.clone());
            put(&mut color, Some(&mut alpha), amount, paint);
            (color, alpha)
        };
        let one = |by: &dyn Fn(usize, usize) -> u8, so: &dyn Fn(usize) -> u8| {
            let mixed = |i: usize| std::array::from_fn(|k| by(i, k));
            let color: Vec<[u8; N]> = (0..count).map(mixed).collect();
            let alpha: Vec<u8> = (0..count).map(|i| mix(alpha[i], 255, so(i))).collect();
            (color, alpha)
        };
        let layer = |i: usize, k: usize| {
            let left = 255 - of(through[i], much(i));
            of(color[i][k], left).saturating_add(of(from[i][k], much(i)))
        };
        assert_eq!(
            laid(Paint::Each(&from, Some(&through))),
            one(&layer, &|i| of(through[i], much(i)))
        );
        for alpha in [255, 200, 1] {
            let ink = Ink {
                color: std::array::from_fn(|k| 250 - 90 * k as u8),
                alpha,
            };
            let part = |i: usize| of(much(i), alpha);
            let inked = |i: usize, k: usize| mix(color[i][k], ink.color[k], part(i));
            assert_eq!(laid(Paint::Even(ink)), one(&inked, &part));
        }
    }
    #[test]
    fn what_is_laid_down_in_runs_is_as_if_each_pixel_had_been_mixed() {
        let mut seed = 7;
        for count in [1, 63, 64, 65, 700] {
            for even in [None, Some(255), Some(90), Some(0)] {
                is_as_each_by_itself::<1>(&mut seed, count, even);
                is_as_each_by_itself::<3>(&mut seed, count, even);
            }
        }
    }

    #[test]
    fn rectangles_match_separate_rows() {
        fn check<const N: usize>(color: [u8; N], transparent: bool) {
            let bounds = Area::new(-4, -3, 99, 17);
            let make = || {
                if transparent {
                    Surface::clear(bounds)
                } else {
                    Surface::filled(bounds, [33; N])
                }
            };
            let (mut actual, mut rows) = (make(), make());
            for area in [
                Area::new(0, 0, 0, 2),
                Area::new(-1, 1, 70, 8),
                Area::new(-7, -9, 124, 22),
            ] {
                for cut in [bounds, Area::new(-2, -5, 97, 7)] {
                    let clip = Clip {
                        area: cut,
                        all: bounds,
                        shapes: Vec::new(),
                    };
                    for alpha in [0, 1, 97, 254, 255] {
                        let ink = Ink { color, alpha };
                        actual.fill(&clip, area, ink);
                        for y in area.top..area.bottom {
                            rows.lay(
                                &clip,
                                [area.left, y],
                                area.right - area.left,
                                Amount::Even(255),
                                Paint::Even(ink),
                            );
                        }
                        assert_eq!(actual.color, rows.color);
                        assert_eq!(actual.alpha, rows.alpha);
                        assert_eq!((actual.work, actual.laid), (rows.work, rows.laid));
                    }
                }
            }
        }
        for transparent in [true, false] {
            check([86], transparent);
            check([188, 9, 124], transparent);
            check([235; 3], transparent);
        }
    }
}
