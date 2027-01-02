//! Filters that hear their own output again.

use super::block::Block;
use super::graph::At;
use super::param::Param;
use std::f64::consts::PI;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pass {
    Low,
    High,
    Band,
    LowShelf,
    HighShelf,
    Peak,
    Notch,
    All,
}
/// The factors of such a filter: three for what comes in and two for what has
/// gone out.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Factors {
    b: [f64; 3],
    a: [f64; 2],
}
const fn only(by: f64) -> Factors {
    Factors {
        b: [by, 0.0, 0.0],
        a: [0.0, 0.0],
    }
}
/// What the standard says for a kind of filter, a frequency as a part of the
/// highest there is, a quality, and a gain in decibels.
pub fn factors(kind: Pass, frequency: f64, q: f64, gain: f64) -> Factors {
    let f = if frequency.is_nan() { 0.0 } else { frequency }.clamp(0.0, 1.0);
    let whole = 10.0_f64.powf(gain / 40.0);
    // At either end, and where nothing has a width, there is nothing left of
    // the formulas but a number.
    let inside = f > 0.0 && f < 1.0;
    let loud = whole * whole;
    let edge = match kind {
        Pass::Low if !inside => Some(f),
        Pass::High if !inside => Some(1.0 - f),
        Pass::LowShelf if !inside => Some(if f > 0.0 { loud } else { 1.0 }),
        Pass::HighShelf if !inside => Some(if f > 0.0 { 1.0 } else { loud }),
        Pass::Peak | Pass::Notch | Pass::All if !inside => Some(1.0),
        Pass::Band if !inside => Some(0.0),
        Pass::Band if q <= 0.0 => Some(1.0),
        Pass::Peak if q <= 0.0 => Some(loud),
        Pass::Notch if q <= 0.0 => Some(0.0),
        Pass::All if q <= 0.0 => Some(-1.0),
        _ => None,
    };
    if let Some(by) = edge {
        return only(by);
    }
    let (sin, cos) = (PI * f).sin_cos();
    let wide = sin / (2.0 * q);
    let wide_db = sin / (2.0 * 10.0_f64.powf(q / 20.0));
    let slope = sin / 2.0 * 2.0_f64.sqrt() * 2.0 * whole.sqrt();
    let (b, a) = match kind {
        Pass::Low => {
            let x = (1.0 - cos) / 2.0;
            ([x, 2.0 * x, x], [1.0 + wide_db, -2.0 * cos, 1.0 - wide_db])
        }
        Pass::High => {
            let x = (1.0 + cos) / 2.0;
            ([x, -2.0 * x, x], [1.0 + wide_db, -2.0 * cos, 1.0 - wide_db])
        }
        Pass::Band => ([wide, 0.0, -wide], [1.0 + wide, -2.0 * cos, 1.0 - wide]),
        Pass::Notch => ([1.0, -2.0 * cos, 1.0], [1.0 + wide, -2.0 * cos, 1.0 - wide]),
        Pass::All => (
            [1.0 - wide, -2.0 * cos, 1.0 + wide],
            [1.0 + wide, -2.0 * cos, 1.0 - wide],
        ),
        Pass::Peak => (
            [1.0 + wide * whole, -2.0 * cos, 1.0 - wide * whole],
            [1.0 + wide / whole, -2.0 * cos, 1.0 - wide / whole],
        ),
        Pass::LowShelf | Pass::HighShelf => {
            let (up, down) = (whole + 1.0, whole - 1.0);
            // The high one is the low one seen from the other end.
            let c = if kind == Pass::LowShelf { cos } else { -cos };
            let turn = if kind == Pass::LowShelf { 1.0 } else { -1.0 };
            (
                [
                    whole * (up - down * c + slope),
                    turn * 2.0 * whole * (down - up * c),
                    whole * (up - down * c - slope),
                ],
                [
                    up + down * c + slope,
                    turn * -2.0 * (down + up * c),
                    up + down * c - slope,
                ],
            )
        }
    };
    Factors {
        b: b.map(|x| x / a[0]),
        a: [a[1] / a[0], a[2] / a[0]],
    }
}
impl Factors {
    /// How loud a frequency comes out and by how much its phase is moved.
    pub fn answer(&self, frequency: f64) -> (f32, f32) {
        let a = [1.0, self.a[0], self.a[1]];
        answer(&self.b, &a, frequency)
    }
}
/// The same for any such filter. A frequency that there is not has no answer.
pub fn answer(b: &[f64], a: &[f64], frequency: f64) -> (f32, f32) {
    if !(0.0..=1.0).contains(&frequency) {
        return (f32::NAN, f32::NAN);
    }
    // The value at a place on the circle, by Horner's scheme.
    let (sin, cos) = (-PI * frequency).sin_cos();
    let at = |all: &[f64]| {
        all.iter().rev().fold((0.0, 0.0), |(re, im), x| {
            (re * cos - im * sin + x, re * sin + im * cos)
        })
    };
    let ((nr, ni), (dr, di)) = (at(b), at(a));
    let d = dr * dr + di * di;
    let (re, im) = ((nr * dr + ni * di) / d, (ni * dr - nr * di) / d);
    (re.hypot(im) as f32, im.atan2(re) as f32)
}

/// What has come in and gone out last, of one channel.
#[derive(Clone, Copy, Default)]
struct Past {
    x: [f64; 2],
    y: [f64; 2],
}
/// Below this nothing can be heard, and numbers get so small that a processor
/// takes long for them.
const NOTHING: f64 = 1e-15;

pub struct Biquad {
    pub kind: Pass,
    past: Vec<Past>,
    known: Option<([f32; 4], Pass, Factors)>,
}
impl Biquad {
    pub fn new() -> Biquad {
        Biquad {
            kind: Pass::Low,
            past: Vec::new(),
            known: None,
        }
    }
    /// It is still heard after its input has ended.
    pub fn rings(&self) -> bool {
        !self.past.is_empty()
    }
    pub fn factors(&self, [f, detune, q, gain]: [f32; 4], rate: f64) -> Factors {
        let f = f64::from(f) * (f64::from(detune) / 1200.0).exp2();
        factors(self.kind, f / (rate / 2.0), q.into(), gain.into())
    }
    pub fn render(&mut self, at: &At, from: &Block, params: &[Param], out: &mut Block) {
        let [frequency, detune, q, gain, ..] = params else {
            return out.rest();
        };
        if from.active {
            self.past.resize(from.count(), Past::default());
        }
        out.open(self.past.len());
        let all = [frequency, detune, q, gain].map(Param::constant);
        if let [Some(f), Some(d), Some(q), Some(g)] = all {
            let now = [f, d, q, g];
            let known = self.known.filter(|k| k.0 == now && k.1 == self.kind);
            let c = match known {
                Some(k) => k.2,
                None => {
                    let c = self.factors(now, at.rate);
                    self.known = Some((now, self.kind, c));
                    c
                }
            };
            for (i, (past, out)) in self.past.iter_mut().zip(out.channels_mut()).enumerate() {
                run(past, from.channel(i), out, |_| c);
            }
        } else {
            let all = frequency.each().zip(detune.each());
            let all = all.zip(q.each().zip(gain.each())).take(at.frames);
            let each: Vec<Factors> = all
                .map(|((f, d), (q, g))| self.factors([f, d, q, g], at.rate))
                .collect();
            for (i, (past, out)) in self.past.iter_mut().zip(out.channels_mut()).enumerate() {
                run(past, from.channel(i), out, |k| {
                    each.get(k).copied().unwrap_or(only(1.0))
                });
            }
        }
        if !from.active && self.past.iter().all(is_still) {
            self.past.clear();
        }
    }
}
fn is_still(p: &Past) -> bool {
    p.x.iter().chain(&p.y).all(|v| v.abs() < NOTHING)
}
#[inline]
fn run(p: &mut Past, from: &[f32], out: &mut [f32], of: impl Fn(usize) -> Factors) {
    let mut s = *p;
    // An input that has ended has no such channel, and is silent.
    let from = from.iter().copied().chain(std::iter::repeat(0.0));
    for (k, (x, out)) in from.zip(out).enumerate() {
        let Factors { b, a } = of(k);
        let x = f64::from(x);
        let y = b[0] * x + b[1] * s.x[0] + b[2] * s.x[1] - a[0] * s.y[0] - a[1] * s.y[1];
        s.x = [x, s.x[0]];
        s.y = [y, s.y[0]];
        *out = y as f32;
    }
    for v in s.x.iter_mut().chain(&mut s.y) {
        // One that has once run away never comes back.
        if v.abs() < NOTHING || !v.is_finite() {
            *v = 0.0;
        }
    }
    *p = s;
}

/// A filter with any factors, up to twenty of each kind.
pub struct Iir {
    pub b: Vec<f64>,
    pub a: Vec<f64>,
    /// What has come in and gone out last, the newest first.
    past: Vec<(Vec<f64>, Vec<f64>)>,
}
impl Iir {
    pub fn new(b: &[f64], a: &[f64]) -> Iir {
        let first = a.first().copied().unwrap_or(1.0);
        let n = b.len().max(a.len());
        let whole = |all: &[f64]| {
            let mut all: Vec<f64> = all.iter().map(|x| x / first).collect();
            all.resize(n, 0.0);
            all
        };
        Iir {
            b: whole(b),
            a: whole(a),
            past: Vec::new(),
        }
    }
    pub fn rings(&self) -> bool {
        !self.past.is_empty()
    }
    pub fn render(&mut self, from: &Block, out: &mut Block) {
        let n = self.b.len();
        if from.active {
            self.past
                .resize_with(from.count(), || (vec![0.0; n], vec![0.0; n]));
        }
        out.open(self.past.len());
        for (i, ((xs, ys), out)) in self.past.iter_mut().zip(out.channels_mut()).enumerate() {
            let from = from.channel(i).iter().copied();
            for (x, out) in from.chain(std::iter::repeat(0.0)).zip(out) {
                xs.rotate_right(1);
                xs[0] = f64::from(x);
                let new: f64 = xs.iter().zip(&self.b).map(|(x, b)| x * b).sum();
                let old: f64 = ys.iter().zip(&self.a[1..]).map(|(y, a)| y * a).sum();
                let y = new - old;
                ys.rotate_right(1);
                ys[0] = y;
                *out = y as f32;
            }
            for v in xs.iter_mut().chain(ys) {
                if v.abs() < NOTHING || !v.is_finite() {
                    *v = 0.0;
                }
            }
        }
        let still = |p: &(Vec<f64>, Vec<f64>)| p.0.iter().chain(&p.1).all(|v| *v == 0.0);
        if !from.active && self.past.iter().all(still) {
            self.past.clear();
        }
    }
}
