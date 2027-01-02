//! Pictures that are made soft as a whole.
//!
//! What is soft has no detail, so the more of it is asked for the fewer pixels
//! are worked on, and the rest is drawn out between them.

use super::area::Area;
use super::shadow::{has_room, reach, soften_each, Mask, SOFTEST};
use super::surface::Surface;
use std::cell::Cell;

/// So many pixels are made soft for one screen, which is some twenty screens
/// full. A page can ask for any number of soft shadows, each as large as the
/// screen, and the reader would be at them for minutes. What comes after is
/// painted with hard edges.
const MOST: usize = 32 << 20;
thread_local! {
    static LEFT: Cell<usize> = const { Cell::new(MOST) };
}
/// A screen is about to be painted.
pub fn begin() {
    LEFT.set(MOST);
}
/// What part of what is allowed has been made soft since then.
pub fn used() -> f32 {
    1.0 - LEFT.get() as f32 / MOST as f32
}
/// Whether so many more are worked on.
fn is_allowed(pixels: usize) -> bool {
    let left = LEFT.get().checked_sub(pixels);
    LEFT.set(left.unwrap_or(0));
    left.is_some()
}

/// From how many pixels on this side each soft one comes: the first of two,
/// and how much the second one counts, out of 256.
struct Between {
    at: usize,
    second: u32,
}
/// One side of the area: which pixels go into each small one, and back.
struct Side {
    /// The small ones, with those around them that only spread into them.
    small: usize,
    step: usize,
    goes_on: bool,
    cells: Vec<Option<(usize, usize)>>,
    back: Vec<Between>,
}
impl Side {
    fn new(
        from: i32,
        count: usize,
        step: usize,
        far: usize,
        ends: [i32; 2],
        goes_on: bool,
    ) -> Self {
        let small = count.div_ceil(step) + 2 * far;
        let (first, last) = (ends[0], ends[1] - 1);
        let cell = |i: usize| {
            let at = from + (i as i32 - far as i32) * step as i32;
            let (mut a, mut b) = (at, at + step as i32 - 1);
            if goes_on {
                // The edge is as if it went on for ever, or it would get darker
                // or lighter there for no reason that is seen.
                (a, b) = (a.clamp(first, last), b.clamp(first, last));
            } else {
                (a, b) = (a.max(first), b.min(last));
            }
            (a <= b).then(|| ((a - first) as usize, (b - first) as usize + 1))
        };
        let back = |i: usize| {
            // From middle to middle.
            let at = (2 * i + 1) * 128 / step + far * 256 - 128;
            Between {
                at: at / 256,
                second: (at % 256) as u32,
            }
        };
        Side {
            small,
            step,
            goes_on,
            cells: (0..small).map(cell).collect(),
            back: (0..count).map(back).collect(),
        }
    }
}
/// How many pixels go into one, along each side, for something this soft.
///
/// With three to the width of the bell curve it can get a twelfth too wide, as
/// boxes are only so many pixels wide. Where that is seen there are more.
fn step(sigma: f32) -> usize {
    let sigma = sigma.min(SOFTEST);
    let parts = if sigma < 18.0 { 3.0 } else { 6.0 };
    (sigma / parts).max(1.0) as usize
}
/// How soft the small one has to be made. To take many pixels as one and to
/// draw them out again makes it somewhat soft already.
fn rest_of(sigma: f32, step: usize) -> f32 {
    match step {
        0 | 1 => sigma,
        n => ((sigma / n as f32).powi(2) - 0.25).max(0.0).sqrt(),
    }
}
/// The small one, made soft.
fn small(across: &Side, down: &Side, sigma: f32, read: impl Fn(usize, usize) -> u8) -> Mask {
    let mut m = Mask {
        area: Area::new(0, 0, across.small as i32, down.small as i32),
        pixels: Vec::with_capacity(across.small * down.small),
    };
    for y in &down.cells {
        for x in &across.cells {
            let (Some(x), Some(y)) = (x, y) else {
                m.pixels.push(0);
                continue;
            };
            let sum: u32 = (y.0..y.1)
                .map(|y| (x.0..x.1).map(|x| u32::from(read(x, y))).sum::<u32>())
                .sum();
            // Without more of the same, what is missing counts as nothing.
            let all = match across.goes_on {
                true => (x.1 - x.0) * (y.1 - y.0),
                false => across.step * down.step,
            } as u32;
            m.pixels.push(((sum + all / 2) / all) as u8);
        }
    }
    soften_each(&mut m, sigma);
    m
}
/// Draws the small one out again.
fn large(m: &Mask, across: &Side, down: &Side, mut write: impl FnMut(usize, u8)) {
    let mut i = 0;
    for y in &down.back {
        let above = &m.pixels[y.at * across.small..][..across.small];
        let below = &m.pixels[(y.at + 1) * across.small..][..across.small];
        for x in &across.back {
            let along = |r: &[u8]| {
                u32::from(r[x.at]) * (256 - x.second) + u32::from(r[x.at + 1]) * x.second
            };
            let v = along(above) * (256 - y.second) + along(below) * y.second;
            write(i, ((v + (1 << 15)) >> 16) as u8);
            i += 1;
        }
    }
}
/// Makes a mask soft that is painted on the screen. It must have room around
/// what is in it.
pub fn soften(m: &mut Mask, sigma: f32) {
    if is_allowed(m.pixels.len()) {
        soften_any(m, sigma);
    }
}
/// The same for one that a script asks for.
pub fn soften_any(m: &mut Mask, sigma: f32) {
    let sigma = sigma.clamp(0.0, SOFTEST).max(0.0);
    let step = step(sigma);
    if step < 2 || m.area.is_empty() {
        return soften_each(m, sigma);
    }
    let sigma = rest_of(sigma, step);
    let far = reach(sigma) as usize + 1;
    let a = m.area;
    let across = Side::new(a.left, a.width(), step, far, [a.left, a.right], false);
    let down = Side::new(a.top, a.height(), step, far, [a.top, a.bottom], false);
    if !has_room(across.small.saturating_mul(down.small)) {
        return;
    }
    let wide = a.width();
    let soft = small(&across, &down, sigma, |x, y| m.pixels[y * wide + x]);
    large(&soft, &across, &down, |i, v| m.pixels[i] = v);
}
/// Whether nothing is left of so many pixels in a layer once they are this soft.
/// Even if all of them go into the same small one, that is no more than half a
/// step from being empty.
pub fn is_lost(pixels: usize, sigma: f32) -> bool {
    let step = step(sigma.clamp(0.0, SOFTEST).max(0.0));
    pixels.saturating_mul(2 * 255) < step * step
}
/// An area of a picture made as soft as a bell curve of this width. Beyond its
/// edges there is more of the same where it `goes_on`, or else nothing.
pub fn blurred<const N: usize>(
    from: &Surface<N>,
    area: Area,
    sigma: f32,
    goes_on: bool,
) -> Surface<N> {
    if !is_allowed(area.pixels()) {
        return sharp(from, area);
    }
    // One that is no number softens nothing.
    let sigma = sigma.clamp(0.0, SOFTEST).max(0.0);
    let step = step(sigma);
    let sigma = rest_of(sigma, step);
    let far = reach(sigma) as usize + 1;
    // What is seen through a box is what is right behind it.
    let own = if goes_on { area } else { from.area };
    let side = |start, count, ends| Side::new(start, count, step, far, ends, goes_on);
    let across = side(area.left, area.width(), [own.left, own.right]);
    let down = side(area.top, area.height(), [own.top, own.bottom]);
    if !has_room(across.small.saturating_mul(down.small)) {
        return sharp(from, area);
    }
    let mut out = Surface::filled(area, [0; N]);
    if area.is_empty() || own.is_empty() {
        return out;
    }
    let start = from.at(own.left, own.top);
    let wide = from.area.width();
    for k in 0..N {
        let soft = small(&across, &down, sigma, |x, y| {
            from.color[start + y * wide + x][k]
        });
        large(&soft, &across, &down, |i, v| out.color[i][k] = v);
    }
    if let Some(a) = &from.alpha {
        let mut alpha = vec![0; out.color.len()];
        let soft = small(&across, &down, sigma, |x, y| a[start + y * wide + x]);
        large(&soft, &across, &down, |i, v| alpha[i] = v);
        out.alpha = Some(alpha);
    }
    out
}

/// An area of a picture as it is.
fn sharp<const N: usize>(from: &Surface<N>, area: Area) -> Surface<N> {
    let mut out = match from.alpha {
        Some(_) => Surface::clear(area),
        None => Surface::filled(area, [0; N]),
    };
    let both = area.and(&from.area);
    for y in both.top..both.bottom.max(both.top) {
        let (a, b, n) = (out.at(both.left, y), from.at(both.left, y), both.width());
        out.color[a..a + n].copy_from_slice(&from.color[b..b + n]);
        if let (Some(to), Some(from)) = (&mut out.alpha, &from.alpha) {
            to[a..a + n].copy_from_slice(&from[b..b + n]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stripes(area: Area) -> Surface<1> {
        let mut s = Surface::filled(area, [255]);
        let wide = area.width();
        for (i, c) in s.color.iter_mut().enumerate() {
            *c = [if i % wide < wide / 2 { 40 } else { 200 }];
        }
        s
    }
    #[test]
    fn an_edge_gets_soft_and_what_is_far_from_it_stays_as_it_is() {
        let area = Area::new(-10, 5, 190, 45);
        for sigma in [1.5, 2.0, 5.0, 9.0, 16.0] {
            let b = blurred(&stripes(area), area, sigma, true);
            let row: Vec<i32> = b.color[200 * 20..][..200]
                .iter()
                .map(|c| c[0].into())
                .collect();
            assert!(
                (row[0] - 40).abs() <= 1 && (row[199] - 200).abs() <= 1,
                "{row:?}"
            );
            assert!(row.windows(2).all(|w| w[1] - w[0] >= -1), "{row:?}");
            // One such width from the edge it is a sixth of the way.
            let (at, other) = (100 - sigma as usize, 100 + sigma as usize);
            let part = f64::from(row[other] - row[at]) / 160.0;
            assert!((0.45..0.85).contains(&part), "{sigma}: {part} {row:?}");
        }
    }
    #[test]
    fn what_has_nothing_around_it_spreads_out_and_loses_nothing() {
        let area = Area::new(0, 0, 60, 60);
        let mut one = Surface::<1>::clear(area);
        let mut all = 0;
        for y in 25..35 {
            for x in 25..35 {
                let at = one.at(x, y);
                one.color[at] = [100];
                all += 100;
                if let Some(a) = &mut one.alpha {
                    a[at] = 200;
                }
            }
        }
        for sigma in [4.0, 7.0] {
            let b = blurred(&one, area, sigma, false);
            let sum: i32 = b.color.iter().map(|c| i32::from(c[0])).sum();
            assert!((sum - all).abs() < all / 8, "{sigma}: {sum} of {all}");
            let alpha = b.alpha.expect("it is seen through");
            assert!(alpha[30 * 60 + 30] < 200 && alpha[30 * 60 + 23] > 0);
        }
    }
    #[test]
    fn what_is_said_to_be_lost_leaves_nothing_behind() {
        let area = Area::new(0, 0, 400, 400);
        let (mut lost, mut kept) = (0, 0);
        for sigma in [2.0, 13.0, 25.0, 60.0, 500.0] {
            for side in [1, 2, 4, 9] {
                let mut s = Surface::<1>::clear(area);
                for i in 0..side * side {
                    let at = s.at(200 + i % side, 200 + i / side);
                    s.color[at] = [255];
                    s.alpha.as_mut().expect("it is seen through")[at] = 255;
                }
                let is_lost = is_lost((side * side) as usize, sigma);
                begin();
                let b = blurred(&s, area, sigma, false);
                let is_any = !b.covered().is_empty();
                assert!(!(is_lost && is_any), "{side} at {sigma}");
                lost += i32::from(is_lost);
                kept += i32::from(is_any);
            }
        }
        assert!(lost > 1 && kept > 5, "{lost} {kept}");
    }
    #[test]
    fn a_page_with_more_soft_pixels_than_anyone_needs_has_hard_edges_after_that() {
        let area = Area::new(0, 0, 60, 20);
        let part = Area::new(20, -5, 50, 15);
        let edge = |s: &Surface<1>| s.color[10 * 30 + 9][0].abs_diff(s.color[10 * 30 + 10][0]);
        begin();
        assert!(edge(&blurred(&stripes(area), part, 4.0, false)) < 40);
        assert!(!is_allowed(usize::MAX));
        let b = blurred(&stripes(area), part, 4.0, false);
        assert_eq!(edge(&b), 160);
        assert_eq!(b.color.len(), part.pixels());
        // The next screen is another matter.
        begin();
        assert!(edge(&blurred(&stripes(area), part, 4.0, false)) < 40);
    }
    #[test]
    fn any_size_and_any_softness_is_worked_out() {
        for (w, h) in [(1, 1), (1, 90), (31, 2), (64, 65)] {
            let area = Area::new(3, -4, 3 + w, h - 4);
            for sigma in [0.0, 0.3, 40.0, 500.0, 1e30] {
                for goes_on in [true, false] {
                    let b = blurred(&stripes(area), area, sigma, goes_on);
                    assert_eq!(b.color.len(), area.pixels());
                }
            }
        }
    }
    #[test]
    fn a_shadow_worked_out_small_is_as_one_worked_out_in_full() {
        let area = Area::new(-7, 3, 293, 163);
        let mut sharp = Mask {
            area,
            pixels: vec![0; area.pixels()],
        };
        for y in 70..90 {
            sharp.pixels[y * 300 + 100..][..100].fill(255);
        }
        for sigma in [6.0, 9.5, 14.0, 22.0] {
            let copy = || Mask {
                area,
                pixels: sharp.pixels.clone(),
            };
            let (mut a, mut b) = (copy(), copy());
            soften(&mut a, sigma);
            soften_each(&mut b, sigma);
            let off = a.pixels.iter().zip(&b.pixels).map(|(a, b)| a.abs_diff(*b));
            assert!(off.clone().max() <= Some(5), "{sigma}: {:?}", off.max());
        }
    }

    #[test]
    fn a_box_is_made_as_soft_as_a_bell_curve_of_the_width_that_was_asked_for() {
        // What is left in the middle of a box that reaches so many widths of
        // the curve from there to each side.
        for (reaches, left) in [(1.0, 0.4661), (1.5, 0.7506), (2.0, 0.9111)] {
            for sigma in [6.0, 12.0, 20.0, 28.0, 38.0, 46.0, 56.0, 80.0, 150.0] {
                let half = (sigma * reaches) as i32;
                let square = Area::new(-half, -half, half, half);
                let area = square.grown(reach(sigma) + 1);
                let mut s = Surface::<1>::clear(area);
                for y in square.top..square.bottom {
                    let at = s.at(square.left, y);
                    s.color[at..at + square.width()].fill([255]);
                }
                begin();
                let middle = blurred(&s, area, sigma, false).color[s.at(0, 0)][0];
                let off = f32::from(middle) - 255.0 * left;
                assert!(off.abs() < 10.0, "{sigma}, {reaches}: {off}");
            }
        }
    }
}
