//! What `filter` does to a shape before it gets to the canvas.

use crate::raster::{soft, soft_reach};
use crate::scene::{Color, DropShadow, Tint};
use tiny_skia::{Pixmap, PixmapPaint, PremultipliedColorU8, Transform};

/// One thing after another that is done to a shape.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// Every color becomes another one.
    Tint(Tint),
    /// All of it gets soft, by the width of the bell curve.
    Blur(f32),
    /// It casts a shadow, which counts as a part of it from then on.
    Shadow(DropShadow),
    /// Only so much of it is left to see.
    Fade(f32),
}

/// A width in the pixels of the canvas, and not more than can be worked out.
pub(super) fn width(sigma: f32, shrink: f32) -> f32 {
    (sigma * shrink).clamp(0.0, 200.0)
}
/// How far beyond a shape these reach.
pub(super) fn reach(steps: &[Step], shrink: f32) -> i32 {
    let one = |s: &Step| match s {
        Step::Tint(_) | Step::Fade(_) => 0,
        Step::Blur(sigma) => soft_reach(width(*sigma, shrink)) + 1,
        Step::Shadow(s) => {
            let [x, y] = s
                .offset
                .map(|x| super::near(x * shrink).abs().ceil() as i32);
            let far = soft_reach(width(s.sigma, shrink)) + 1;
            far.saturating_add(x.max(y))
        }
    };
    steps.iter().map(one).fold(0, i32::saturating_add)
}
/// Runs a shape through all of them. There is room around it in the layer.
pub(super) fn run(layer: &mut Pixmap, steps: &[Step], shrink: f32) {
    for s in steps {
        match s {
            Step::Tint(t) => tint(layer, t),
            Step::Blur(sigma) => blur(layer, width(*sigma, shrink)),
            Step::Fade(part) => fade(layer, *part),
            Step::Shadow(s) => {
                let mut under = cast(layer, width(s.sigma, shrink), s.color);
                let [x, y] = s.offset.map(|x| super::near(x * shrink).round() as i32);
                let over = PixmapPaint::default();
                let as_is = Transform::identity();
                if [x, y] != [0; 2] {
                    let Some(mut moved) = Pixmap::new(layer.width(), layer.height()) else {
                        return;
                    };
                    moved.draw_pixmap(x, y, under.as_ref(), &over, as_is, None);
                    under = moved;
                }
                under.draw_pixmap(0, 0, layer.as_ref(), &over, as_is, None);
                *layer = under;
            }
        }
    }
}
/// The shadow of a layer, in its place.
pub(super) fn cast(layer: &Pixmap, sigma: f32, color: Color) -> Pixmap {
    let mut amount: Vec<u8> = layer.pixels().iter().map(|p| p.alpha()).collect();
    soft(&mut amount, layer.width() as usize, sigma);
    let mut under = layer.clone();
    let color = super::tiny(color).premultiply();
    for (p, a) in under.pixels_mut().iter_mut().zip(amount) {
        let part = |c: f32| (c * f32::from(a) + 0.5) as u8;
        let a = part(color.alpha());
        let [r, g, b] = [color.red(), color.green(), color.blue()].map(|c| part(c).min(a));
        *p = PremultipliedColorU8::from_rgba(r, g, b, a).unwrap_or(*p);
    }
    under
}
fn blur(layer: &mut Pixmap, sigma: f32) {
    if sigma <= 0.0 {
        return;
    }
    let wide = layer.width() as usize;
    let of = |p: &PremultipliedColorU8| [p.red(), p.green(), p.blue(), p.alpha()];
    let mut parts: [Vec<u8>; 4] =
        std::array::from_fn(|i| layer.pixels().iter().map(|p| of(p)[i]).collect());
    for p in &mut parts {
        soft(p, wide, sigma);
    }
    let [r, g, b, a] = &parts;
    let colors = r.iter().zip(g).zip(b).zip(a);
    for (p, (((r, g), b), a)) in layer.pixels_mut().iter_mut().zip(colors) {
        let [r, g, b] = [r, g, b].map(|c| *c.min(a));
        *p = PremultipliedColorU8::from_rgba(r, g, b, *a).unwrap_or(*p);
    }
}
/// Where nothing is, nothing comes to be. Most pixels are like the one before.
fn tint(layer: &mut Pixmap, tint: &Tint) {
    let mut last: Option<(PremultipliedColorU8, PremultipliedColorU8)> = None;
    for p in layer.pixels_mut() {
        if p.alpha() == 0 {
            continue;
        }
        if let Some((_, made)) = last.filter(|l| l.0 == *p) {
            *p = made;
            continue;
        }
        let c = p.demultiply();
        let c = [c.red(), c.green(), c.blue(), c.alpha()].map(|x| f32::from(x) / 255.0);
        let [r, g, b, a] = tint.of(c).map(|x| (x * 255.0 + 0.5) as u8);
        let made = tiny_skia::ColorU8::from_rgba(r, g, b, a).premultiply();
        last = Some((*p, made));
        *p = made;
    }
}
/// Leaves so much of all that is there.
pub(super) fn fade(layer: &mut Pixmap, part: f32) {
    if part >= 1.0 {
        return;
    }
    let part = part.max(0.0);
    for p in layer.pixels_mut() {
        let less = |c: u8| (f32::from(c) * part + 0.5) as u8;
        let a = less(p.alpha());
        let [r, g, b] = [p.red(), p.green(), p.blue()].map(|c| less(c).min(a));
        *p = PremultipliedColorU8::from_rgba(r, g, b, a).unwrap_or(*p);
    }
}
