//! Pictures at the size they are shown at.

use super::area::Area;
use super::cover::of;
use super::surface::{grey, tone};
use crate::scene::Image;
use std::rc::Rc;

/// The pixels of an area. Colors are multiplied with the alpha if there is
/// one. Whoever keeps them for later has them in common with whoever paints.
#[derive(Clone)]
pub struct Patch<const N: usize> {
    pub area: Area,
    pub color: Rc<Vec<[u8; N]>>,
    pub alpha: Option<Rc<Vec<u8>>>,
}

/// Paints drawings, which only the program around this crate can read.
pub trait Drawings {
    /// The pixels of `part` of a drawing that is `size` large, four bytes for
    /// each, colors multiplied with the alpha.
    fn draw(&self, svg: &Rc<str>, size: [u32; 2], part: Area) -> Option<Vec<u8>>;
}

impl<const N: usize> Patch<N> {
    pub fn new(area: Area, color: Vec<[u8; N]>, alpha: Option<Vec<u8>>) -> Self {
        Patch {
            area,
            color: Rc::new(color),
            alpha: alpha.map(Rc::new),
        }
    }
    /// From four bytes a pixel, multiplied with their alpha.
    pub fn from_rgba(area: Area, rgba: &[u8]) -> Option<Self> {
        if area.pixels().checked_mul(4) != Some(rgba.len()) {
            return None;
        }
        let pixels = rgba.chunks_exact(4);
        let clear = pixels.clone().any(|p| p[3] < 255);
        let color = pixels.clone().map(|p| tone([p[0], p[1], p[2]])).collect();
        let alpha = clear.then(|| pixels.map(|p| p[3]).collect());
        Some(Self::new(area, color, alpha))
    }
    /// The part `seen` of a picture that fills `to`.
    pub fn scaled(image: &Image, to: Area, seen: Area, pixelated: bool) -> Option<Self> {
        let seen = seen.and(&to);
        if seen.is_empty() {
            return None;
        }
        match image.each()? {
            1 => Self::made::<1>(image, to, seen, pixelated),
            2 => Self::made::<2>(image, to, seen, pixelated),
            _ => Self::made::<4>(image, to, seen, pixelated),
        }
    }
    /// The same from so many bytes for each pixel.
    fn made<const S: usize>(image: &Image, to: Area, seen: Area, pixelated: bool) -> Option<Self> {
        let [w, h] = image.size.map(|v| v as usize);
        let ratio = [w as f64 / to.width() as f64, h as f64 / to.height() as f64];
        if ratio == [1.0; 2] {
            return Some(Self::as_it_is::<S>(image, to, seen));
        }
        let from = [seen.left - to.left, seen.top - to.top].map(|v| v as usize);
        let count = [seen.width(), seen.height()];
        let smaller = !pixelated && ratio[0] >= 1.0 && ratio[1] >= 1.0 && ratio != [1.0; 2];
        let across = Weights::new(w, to.width(), from[0], count[0], pixelated);
        let down = Weights::new(h, to.height(), from[1], count[1], pixelated);
        let part = &image.rgba[down.first * w * S..down.last * w * S];
        let least = part.chunks(4096).map(|c| {
            let alphas = c.chunks_exact(S).map(alpha::<S>);
            alphas.fold(255, u8::min)
        });
        let clear = S > 1 && least.min().is_some_and(|a| a < 255);
        let lit = smaller && !clear && is_photo::<S>(part);
        let all = Resize::<S> {
            rgba: &image.rgba,
            size: [w, h],
            across: &across,
            down: &down,
            shrink: smaller.then_some(Shrink {
                ratio,
                from,
                count,
                lit,
            }),
        };
        let mut planes: Vec<Vec<u8>> = (0..N)
            .map(|k| match (N, clear) {
                (1, false) => all.plane(light::<S>),
                (1, true) => all.plane(|p| of(light::<S>(p), alpha::<S>(p))),
                (_, false) => all.plane(|p| p[if S < 4 { 0 } else { k }]),
                (_, true) => all.plane(|p| of(p[if S < 4 { 0 } else { k }], alpha::<S>(p))),
            })
            .collect();
        let alpha = clear.then(|| all.plane(alpha::<S>));
        // The cubic goes a little beyond the numbers it is between, and a
        // color can not be more than its alpha.
        if let Some(a) = &alpha {
            for p in &mut planes {
                p.iter_mut().zip(a).for_each(|(c, &a)| *c = (*c).min(a));
            }
        }
        let pixels = 0..count[0] * count[1];
        let color = pixels.map(|i| std::array::from_fn(|k| planes[k][i]));
        Some(Self::new(seen, color.collect(), alpha))
    }
    /// The same for one that has the size it is shown at already.
    fn as_it_is<const S: usize>(image: &Image, to: Area, seen: Area) -> Self {
        let w = image.size[0] as usize;
        let mut color = Vec::with_capacity(seen.pixels());
        let mut alphas = Vec::with_capacity(seen.pixels());
        for y in seen.top..seen.bottom {
            let from = (y - to.top) as usize * w + (seen.left - to.left) as usize;
            let row = &image.rgba[from * S..(from + seen.width()) * S];
            color.extend(row.chunks_exact(S).map(|p| {
                let c: [u8; N] = match S {
                    4 => tone([p[0], p[1], p[2]]),
                    _ => [p[0]; N],
                };
                match alpha::<S>(p) {
                    255 => c,
                    a => c.map(|c| of(c, a)),
                }
            }));
            if S > 1 {
                alphas.extend(row.chunks_exact(S).map(alpha::<S>));
            }
        }
        let clear = alphas.iter().any(|a| *a < 255);
        Self::new(seen, color, clear.then_some(alphas))
    }
    pub fn row(&self, y: i32) -> (&[[u8; N]], Option<&[u8]>) {
        let w = self.area.width();
        let at = (y - self.area.top) as usize * w;
        (
            &self.color[at..at + w],
            self.alpha.as_ref().map(|a| &a[at..at + w]),
        )
    }
}

/// The alpha of one of so many bytes.
fn alpha<const S: usize>(p: &[u8]) -> u8 {
    match S {
        1 => 255,
        _ => p[S - 1],
    }
}
/// How bright one of so many bytes is.
fn light<const S: usize>(p: &[u8]) -> u8 {
    match S {
        4 => grey(p[0], p[1], p[2]),
        _ => p[0],
    }
}
/// Whether a picture is more than paper with something written on it. Fine
/// lines on paper are mixed as numbers, the way they were drawn to look;
/// anything else as light, or bright spots among dark ones would be lost.
fn is_photo<const S: usize>(pixels: &[u8]) -> bool {
    let step = (pixels.len() / S / 2000).max(1);
    let (mut all, mut flat) = (0, 0);
    for p in pixels.chunks_exact(S).step_by(step) {
        all += 1;
        flat += usize::from(!(12..=243).contains(&light::<S>(p)));
    }
    flat * 3 < all
}

/// Which pixels of a picture go into each one that is shown, in one of the
/// two directions.
struct Weights {
    first: usize,
    /// The one after the last that is needed.
    last: usize,
    /// For each result where its pixels begin and where their weights are.
    each: Vec<(usize, usize, usize)>,
    parts: Vec<f32>,
}
impl Weights {
    fn new(from: usize, to: usize, start: usize, count: usize, nearest: bool) -> Self {
        let ratio = from as f32 / to as f32;
        let mut w = Weights {
            first: from,
            last: 0,
            each: Vec::with_capacity(count),
            parts: Vec::new(),
        };
        for i in 0..count {
            let i = (start + i) as f32;
            let at = w.parts.len();
            let begin;
            if nearest || from == to {
                begin = (((i + 0.5) * ratio) as usize).min(from - 1);
                w.parts.push(1.0);
            } else if from > to {
                // Every pixel counts as far as it is within the one shown.
                let (a, b) = (i * ratio, ((i + 1.0) * ratio).min(from as f32));
                begin = (a as usize).min(from - 1);
                let end = (b.ceil() as usize).clamp(begin + 1, from);
                for k in begin..end {
                    let part = b.min(k as f32 + 1.0) - a.max(k as f32);
                    w.parts.push(part.max(0.0));
                }
            } else {
                // Four pixels around the place, by a cubic that goes through
                // them. Beyond the edge the last one goes on.
                let c = (i + 0.5) * ratio - 0.5;
                let low = c.floor();
                let t = c - low;
                let four = [
                    ((-0.5 * t + 1.0) * t - 0.5) * t,
                    (1.5 * t - 2.5) * t * t + 1.0,
                    ((-1.5 * t + 2.0) * t + 0.5) * t,
                    (0.5 * t - 0.5) * t * t,
                ];
                let place = |k: usize| (low as i64 + k as i64 - 1).clamp(0, from as i64 - 1);
                begin = place(0) as usize;
                let end = place(3) as usize + 1;
                w.parts.resize(at + end - begin, 0.0);
                for (k, part) in four.iter().enumerate() {
                    w.parts[at + place(k) as usize - begin] += part;
                }
            }
            let parts = &mut w.parts[at..];
            let sum: f32 = parts.iter().sum();
            parts.iter_mut().for_each(|p| *p /= sum);
            let end = begin + parts.len();
            w.first = w.first.min(begin);
            w.last = w.last.max(end);
            w.each.push((begin, at, w.parts.len()));
        }
        w
    }
}

/// A picture on its way to another size.
struct Resize<'a, const S: usize> {
    rgba: &'a [u8],
    size: [usize; 2],
    across: &'a Weights,
    down: &'a Weights,
    shrink: Option<Shrink>,
}
/// How a picture gets smaller in both directions.
struct Shrink {
    /// Pixels of it to one that is shown.
    ratio: [f64; 2],
    /// The first one that is needed of those shown, and how many there are.
    from: [usize; 2],
    count: [usize; 2],
    /// Whether light is added up in place of numbers.
    lit: bool,
}
impl<const S: usize> Resize<'_, S> {
    /// One number for each pixel that is shown, from what `of` takes from
    /// those of the picture.
    fn plane(&self, of: impl Fn(&[u8]) -> u8) -> Vec<u8> {
        match &self.shrink {
            Some(s) => self.smaller(s, of),
            None => self.other(of),
        }
    }
    /// Every pixel counts as far as it is within the one shown. Whole rows
    /// are added up before anything is done along them, which is the part
    /// that goes fast.
    fn smaller(&self, s: &Shrink, of: impl Fn(&[u8]) -> u8) -> Vec<u8> {
        let [w, h] = self.size;
        let [rx, ry] = s.ratio;
        let left = (s.from[0] as f64 * rx) as usize;
        let right = (((s.from[0] + s.count[0]) as f64 * rx).ceil() as usize).min(w);
        // For each result the first pixel, the one after the last, and how
        // much of these two counts.
        let ends: Vec<(usize, usize, f32, f32)> = (0..s.count[0])
            .map(|i| {
                let a = (s.from[0] + i) as f64 * rx - left as f64;
                let b = (a + rx).min((right - left) as f64);
                let (first, end) = (a as usize, b.ceil() as usize);
                let more = (a - first as f64) as f32;
                (first, end, more, (end as f64 - b) as f32)
            })
            .collect();
        let part = 1.0 / (rx * ry) as f32;
        let mut line = vec![0.0f32; right - left];
        let mut have = usize::MAX;
        let mut sums = vec![0.0f32; right - left];
        let mut out = Vec::with_capacity(s.count[0] * s.count[1]);
        for j in 0..s.count[1] {
            let a = (s.from[1] + j) as f64 * ry;
            let b = (a + ry).min(h as f64);
            sums.fill(0.0);
            for y in a as usize..(b.ceil() as usize).min(h) {
                if have != y {
                    have = y;
                    let row = &self.rgba[(y * w + left) * S..(y * w + right) * S];
                    for (v, p) in line.iter_mut().zip(row.chunks_exact(S)) {
                        let c = f32::from(of(p));
                        // The square is close to how much light a number is.
                        *v = if s.lit { c * c } else { c };
                    }
                }
                let much = (b.min(y as f64 + 1.0) - a.max(y as f64)) as f32;
                for (s, v) in sums.iter_mut().zip(&line) {
                    *s += v * much;
                }
            }
            for &(first, end, less, over) in &ends {
                let own = &sums[first..end];
                let all: f32 = own.iter().sum();
                let v = (all - own[0] * less - own[own.len() - 1] * over) * part;
                let v = if s.lit { v.max(0.0).sqrt() } else { v };
                out.push((v + 0.5) as u8);
            }
        }
        out
    }
    fn other(&self, of: impl Fn(&[u8]) -> u8) -> Vec<u8> {
        let (across, down) = (self.across, self.down);
        let width = self.size[0];
        let count = across.each.len();
        let mut out = Vec::with_capacity(count * down.each.len());
        let mut line = vec![0.0f32; across.last - across.first];
        // Rows that were read already.
        let mut rows: Vec<(usize, Vec<f32>)> = Vec::new();
        let mut sums = vec![0.0f32; count];
        for &(begin, a, b) in &down.each {
            sums.fill(0.0);
            for (y, &part) in (begin..).zip(&down.parts[a..b]) {
                let have = rows.iter().position(|r| r.0 == y);
                let have = have.unwrap_or_else(|| {
                    let from = (y * width + across.first) * S;
                    let row = &self.rgba[from..(y * width + across.last) * S];
                    for (v, p) in line.iter_mut().zip(row.chunks_exact(S)) {
                        *v = f32::from(of(p));
                    }
                    let each = across.each.iter().map(|&(begin, a, b)| {
                        let from = &line[begin - across.first..][..b - a];
                        let parts = &across.parts[a..b];
                        from.iter().zip(parts).map(|(v, p)| v * p).sum::<f32>()
                    });
                    // One row that nobody needs any more gives its room.
                    let spare = rows.iter().position(|r| r.0 < begin);
                    let mut own = spare.map_or_else(Vec::new, |i| rows.swap_remove(i).1);
                    own.clear();
                    own.extend(each);
                    rows.push((y, own));
                    rows.len() - 1
                });
                for (s, v) in sums.iter_mut().zip(&rows[have].1) {
                    *s += v * part;
                }
            }
            out.extend(sums.iter().map(|&v| (v + 0.5).clamp(0.0, 255.0) as u8));
        }
        out
    }
}
