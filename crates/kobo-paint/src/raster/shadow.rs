//! Soft edges.

use super::area::Area;
use super::blur::soften;
use super::cover::Cover;
use super::outline::Round;
use super::surface::ROOM;

/// How much each pixel of an area gets.
pub struct Mask {
    pub area: Area,
    pub pixels: Vec<u8>,
}

/// Softer than this many pixels nothing gets. An edge is then as wide as the
/// screen, and a page may ask for any number.
pub const SOFTEST: f32 = 500.0;

/// Whether there is room for a mask of so many pixels. One that is thin and
/// long gets very large by what is around it.
pub fn has_room(pixels: usize) -> bool {
    pixels <= ROOM
}

/// How wide each of three boxes is that together are as soft as a bell curve
/// of this width, half of it to either side.
fn boxes(sigma: f32) -> [usize; 3] {
    let sigma = sigma.clamp(0.0, SOFTEST);
    // A box of width w spreads by (w * w - 1) / 12, and the spreads add up.
    let ideal = (4.0 * sigma * sigma + 1.0).sqrt();
    let low = ((ideal as usize).max(1) - 1) / 2;
    let spread = |h: usize| ((2 * h + 1) * (2 * h + 1) - 1) as f32 / 12.0;
    let wanted = sigma * sigma;
    // One, two or three of them are a step wider, whatever comes closest.
    let mut best = [low; 3];
    for wider in 1..=3 {
        let mut b = [low; 3];
        b[..wider].fill(low + 1);
        let off = |b: &[usize; 3]| (b.iter().map(|&h| spread(h)).sum::<f32>() - wanted).abs();
        if off(&b) < off(&best) {
            best = b;
        }
    }
    best
}
/// How far something soft reaches beyond its sharp edge.
pub fn reach(sigma: f32) -> i32 {
    boxes(sigma).iter().sum::<usize>() as i32
}

/// Makes each number the middle of those around it, `half` to either side.
fn average(from: &[u8], to: &mut [u8], step: usize, count: usize, half: usize) {
    // Half is no more than `SOFTEST`, so all of these fit.
    let part = (1 << 24) / (2 * half as u32 + 1);
    let at = |i: usize| u32::from(from[i * step]);
    let mut sum: u32 = (0..half.min(count)).map(at).sum();
    for i in 0..count {
        if i + half < count {
            sum += at(i + half);
        }
        to[i * step] = ((sum * part + (1 << 23)) >> 24) as u8;
        if i >= half {
            sum -= at(i - half);
        }
    }
}
/// Makes a mask soft, each pixel of it by itself, which takes long for one that
/// is large.
pub fn soften_each(m: &mut Mask, sigma: f32) {
    let (w, h) = (m.area.width(), m.area.height());
    let mut other = vec![0; m.pixels.len()];
    for half in boxes(sigma) {
        if half == 0 {
            continue;
        }
        for (a, b) in m.pixels.chunks_exact(w).zip(other.chunks_exact_mut(w)) {
            average(a, b, 1, w, half);
        }
        std::mem::swap(&mut m.pixels, &mut other);
    }
    // Down the columns a whole row is added at a time, which goes along with
    // how memory is read.
    let mut sums = vec![0u32; w];
    for half in boxes(sigma) {
        if half == 0 {
            continue;
        }
        let part = (1 << 24) / (2 * half as u32 + 1);
        sums.fill(0);
        let row = |y: usize| y * w..(y + 1) * w;
        for y in 0..half.min(h) {
            for (s, &v) in sums.iter_mut().zip(&m.pixels[row(y)]) {
                *s += u32::from(v);
            }
        }
        for y in 0..h {
            if y + half < h {
                for (s, &v) in sums.iter_mut().zip(&m.pixels[row(y + half)]) {
                    *s += u32::from(v);
                }
            }
            for (o, &s) in other[row(y)].iter_mut().zip(&sums) {
                *o = ((s * part + (1 << 23)) >> 24) as u8;
            }
            if y >= half {
                for (s, &v) in sums.iter_mut().zip(&m.pixels[row(y - half)]) {
                    *s -= u32::from(v);
                }
            }
        }
        std::mem::swap(&mut m.pixels, &mut other);
    }
}

/// A soft box of any size. Between its corners all is the same along each
/// side, so only a small one is made soft and the rest of it is drawn out.
pub struct Soft {
    /// All pixels that get anything.
    pub area: Area,
    /// How much of the edges is as in the small one, from either end.
    ends: [i32; 2],
    small: Small,
}
enum Small {
    /// What each column and each row get. Corners that are square, or hardly
    /// round beside how soft they are, are no more than the two multiplied.
    Sides(Vec<u8>, Vec<u8>),
    Mask(Mask),
    /// What is seen of one that is too large to be made whole, in its place.
    Part(Mask),
}
impl Soft {
    /// Only what is in `seen` has to be right.
    pub fn new(round: &Round, sigma: f32, seen: &Area) -> Self {
        let far = reach(sigma);
        let most = round.radii.iter().flatten().fold(0.0f32, |a, &b| a.max(b));
        let (w, h) = (round.area.width() as i32, round.area.height() as i32);
        let area = round.area.grown(far);
        if most <= sigma * 0.6 {
            // Longer than this and the middle is full.
            let end = 2 * far + 1;
            let line = |long: i32| {
                let long = long.min(2 * end) as usize;
                let mut m = vec![0; long + 2 * far as usize];
                m[far as usize..far as usize + long].fill(255);
                let mut other = m.clone();
                for half in boxes(sigma) {
                    average(&m, &mut other, 1, m.len(), half);
                    std::mem::swap(&mut m, &mut other);
                }
                m
            };
            return Soft {
                area,
                ends: [end + far; 2],
                small: Small::Sides(line(w), line(h)),
            };
        }
        let end = most.ceil() as i32 + far + 1;
        let (sw, sh) = (w.min(2 * end), h.min(2 * end));
        let small = Round {
            area: Area::new(far, far, far + sw, far + sh),
            radii: round.radii,
            bends: round.bends,
        };
        let all = small.area.grown(far);
        // What is this far from what is seen has no part in it.
        let part = area.and(&seen.grown(far));
        if !has_room(all.pixels().min(part.pixels())) {
            return Soft {
                area,
                ends: [0; 2],
                small: Small::Part(Mask {
                    area: Area::default(),
                    pixels: Vec::new(),
                }),
            };
        }
        if all.pixels() > part.pixels() {
            let mut mask = Mask {
                area: part,
                pixels: vec![0; part.pixels()],
            };
            if !part.is_empty() {
                fill(&mut mask, round.cover(part));
                soften(&mut mask, sigma);
            }
            return Soft {
                area,
                ends: [0; 2],
                small: Small::Part(mask),
            };
        }
        let mut mask = Mask {
            area: all,
            pixels: vec![0; all.pixels()],
        };
        fill(&mut mask, small.cover(all));
        soften(&mut mask, sigma);
        Soft {
            area,
            ends: [end + far; 2],
            small: Small::Mask(mask),
        }
    }
    /// What the pixels of a row get.
    pub fn row(&self, x: i32, y: i32, row: &mut [u8]) {
        let (w, h) = match &self.small {
            Small::Part(m) => {
                let all = m.area;
                row.fill(0);
                let (from, to) = (x.max(all.left), (x + row.len() as i32).min(all.right));
                if y >= all.top && y < all.bottom && from < to {
                    let at = (y - all.top) as usize * all.width() + (from - all.left) as usize;
                    let count = (to - from) as usize;
                    row[(from - x) as usize..][..count].copy_from_slice(&m.pixels[at..at + count]);
                }
                return;
            }
            Small::Sides(a, b) => (a.len(), b.len()),
            Small::Mask(m) => (m.area.width(), m.area.height()),
        };
        // From a place in the large one to the same in the small one.
        let inner = |at: i32, all: usize, small: usize, end: i32| -> Option<usize> {
            let all = all as i32;
            if at < 0 || at >= all {
                return None;
            }
            let small = small as i32;
            Some(if at < end.min(small) {
                at
            } else if all - at <= end {
                small - (all - at)
            } else {
                small / 2
            } as usize)
        };
        let Some(j) = inner(y - self.area.top, self.area.height(), h, self.ends[1]) else {
            return row.fill(0);
        };
        for (i, v) in row.iter_mut().enumerate() {
            let at = x + i as i32 - self.area.left;
            *v = match inner(at, self.area.width(), w, self.ends[0]) {
                None => 0,
                Some(i) => match &self.small {
                    Small::Sides(a, b) => super::cover::of(a[i], b[j]),
                    Small::Mask(m) | Small::Part(m) => m.pixels[j * w + i],
                },
            };
        }
    }
}

/// Puts a shape into a mask.
pub fn fill(m: &mut Mask, c: Cover) {
    let (w, area) = (m.area.width(), m.area);
    c.each(|y, x, count, amount| {
        let at = (y - area.top) as usize * w + (x - area.left) as usize;
        for v in &mut m.pixels[at..at + count as usize] {
            *v = (*v).max(amount);
        }
    });
}
