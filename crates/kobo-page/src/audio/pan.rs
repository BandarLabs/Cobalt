//! Where a sound comes from: more from one side than from the other, softer
//! from far away.

use super::block::Block;
use super::graph::At;
use super::param::Param;
use std::f64::consts::{FRAC_PI_2, PI};

type V = [f64; 3];
fn minus(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn long(a: V) -> f64 {
    dot(a, a).sqrt()
}
/// `None` for one that is as good as nothing.
fn unit(a: V) -> Option<V> {
    let n = long(a);
    (n > 1e-12 && n.is_finite()).then(|| a.map(|x| x / n))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fades {
    Linear,
    Inverse,
    Exponential,
}
#[derive(Clone, Copy, Debug)]
pub struct Panner {
    pub fades: Fades,
    pub near: f64,
    pub far: f64,
    pub rolloff: f64,
    pub inner: f64,
    pub outer: f64,
    pub outer_gain: f64,
    /// The page would have it sound as a head hears it. There are no tables of
    /// that which are ours to give away, so it is done as without.
    pub by_head: bool,
}
impl Default for Panner {
    fn default() -> Self {
        Panner {
            fades: Fades::Inverse,
            near: 1.0,
            far: 10_000.0,
            rolloff: 1.0,
            inner: 360.0,
            outer: 360.0,
            outer_gain: 0.0,
            by_head: false,
        }
    }
}
/// Where the source and the listener are in one frame.
#[derive(Clone, Copy)]
struct Scene {
    source: V,
    faces: V,
    listener: V,
    forward: V,
    up: V,
}
impl Panner {
    fn distance(&self, d: f64) -> f64 {
        match self.fades {
            Fades::Linear => {
                let (near, far) = (self.near.min(self.far), self.near.max(self.far));
                let rolloff = self.rolloff.clamp(0.0, 1.0);
                if near == far {
                    return 1.0 - rolloff;
                }
                1.0 - rolloff * (d.clamp(near, far) - near) / (far - near)
            }
            _ if self.near <= 0.0 => 0.0,
            Fades::Inverse => {
                self.near / (self.near + self.rolloff * (d.max(self.near) - self.near))
            }
            Fades::Exponential => (d.max(self.near) / self.near).powf(-self.rolloff),
        }
    }
    fn cone(&self, s: &Scene) -> f64 {
        let Some(faces) = unit(s.faces).filter(|_| self.inner != 360.0 || self.outer != 360.0)
        else {
            return 1.0;
        };
        let Some(to) = unit(minus(s.listener, s.source)) else {
            return 1.0;
        };
        let angle = dot(to, faces).clamp(-1.0, 1.0).acos().to_degrees();
        let (inner, outer) = (self.inner.abs() / 2.0, self.outer.abs() / 2.0);
        if angle <= inner {
            1.0
        } else if angle >= outer {
            self.outer_gain
        } else {
            let x = (angle - inner) / (outer - inner);
            1.0 - x + self.outer_gain * x
        }
    }
    /// How far to a side the sound is, from -90 to 90 degrees, and how loud.
    fn place(&self, s: &Scene) -> (f64, f64) {
        let way = minus(s.source, s.listener);
        let gain = self.cone(s) * self.distance(long(way));
        (azimuth(way, s), gain)
    }
    pub fn render(
        &self,
        at: &At,
        from: &Block,
        own: &[Param],
        listener: &[Param],
        out: &mut Block,
    ) {
        if !from.active || own.len() < 6 || listener.len() < 9 {
            return out.rest();
        }
        if from.silent {
            return out.be_silent(2);
        }
        out.open(2);
        let all = || own[..6].iter().chain(&listener[..9]);
        let mono = from.count() == 1;
        let of = |v: [f64; 15]| {
            let [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o] = v;
            let s = Scene {
                source: [a, b, c],
                faces: [d, e, f],
                listener: [g, h, i],
                forward: [j, k, l],
                up: [m, n, o],
            };
            let (side, gain) = self.place(&s);
            ways(side, mono).map(|x| (x * gain) as f32)
        };
        let still = all().all(|p| p.constant().is_some());
        let mut now = [0.0; 15];
        let mut each: [_; 15] = std::array::from_fn(|i| match i < 6 {
            true => own[i].each(),
            false => listener[i - 6].each(),
        });
        let mut next = move || {
            now.iter_mut()
                .zip(&mut each)
                .for_each(|(v, e)| *v = f64::from(e.next().unwrap_or(0.0)));
            of(now)
        };
        let first = next();
        let (l, r) = out.pair_mut();
        let (a, b) = (from.channel(0), from.channel(from.count().min(2) - 1));
        let all = l.iter_mut().zip(r).zip(a.iter().zip(b));
        let mut g = first;
        for (k, ((l, r), (a, b))) in all.enumerate().take(at.frames) {
            if !still && k > 0 {
                g = next();
            }
            *l = a * g[0] + b * g[1];
            *r = a * g[2] + b * g[3];
        }
    }
}
/// How much of the left and of the right goes to the left, and to the right.
/// One channel counts as the left.
fn ways(side: f64, mono: bool) -> [f64; 4] {
    if mono {
        let (r, l) = ((side + 90.0) / 180.0 * FRAC_PI_2).sin_cos();
        return [l, 0.0, r, 0.0];
    }
    let left = side <= 0.0;
    let x = if left {
        (side + 90.0) / 90.0
    } else {
        side / 90.0
    };
    let (r, l) = (x * FRAC_PI_2).sin_cos();
    match left {
        true => [1.0, l, 0.0, r],
        false => [l, 0.0, r, 1.0],
    }
}
fn azimuth(way: V, s: &Scene) -> f64 {
    let Some(way) = unit(way) else { return 0.0 };
    let right = cross(s.forward, s.up);
    let (Some(right), Some(forward)) = (unit(right), unit(s.forward)) else {
        return 0.0;
    };
    let up = cross(right, forward);
    let over = dot(way, up);
    let level = minus(way, up.map(|x| x * over));
    let Some(level) = unit(level) else { return 0.0 };
    let mut angle = dot(level, right).clamp(-1.0, 1.0).acos() * 180.0 / PI;
    if dot(level, forward) < 0.0 {
        angle = 360.0 - angle;
    }
    angle = match (0.0..=270.0).contains(&angle) {
        true => 90.0 - angle,
        false => 450.0 - angle,
    };
    // Behind the listener is heard like in front.
    let angle = angle.clamp(-180.0, 180.0);
    if angle < -90.0 {
        -180.0 - angle
    } else if angle > 90.0 {
        180.0 - angle
    } else {
        angle
    }
}

/// A sound that is moved from one side to the other.
pub fn stereo(from: &Block, pan: &Param, out: &mut Block) {
    if !from.active {
        return out.rest();
    }
    if from.silent {
        return out.be_silent(2);
    }
    out.open(2);
    let mono = from.count() == 1;
    let of = |pan: f32| ways(f64::from(pan) * 90.0, mono).map(|x| x as f32);
    let (l, r) = out.pair_mut();
    let (a, b) = (from.channel(0), from.channel(from.count().min(2) - 1));
    let all = l.iter_mut().zip(r).zip(a.iter().zip(b));
    let mix = |((l, r), (a, b)): ((&mut f32, &mut f32), (&f32, &f32)), g: [f32; 4]| {
        *l = a * g[0] + b * g[1];
        *r = a * g[2] + b * g[3];
    };
    match pan.constant() {
        Some(p) => {
            let g = of(p);
            all.for_each(|x| mix(x, g));
        }
        None => all.zip(pan.each()).for_each(|(x, p)| mix(x, of(p))),
    }
}
