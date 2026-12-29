//! Makes loud sound softer, so that many sounds together do not get too loud.

use super::block::Block;
use super::graph::At;
use super::param::Param;
use std::f64::consts::FRAC_PI_2;

/// It hears everything so many seconds before it lets it out, so that it can
/// be ready for what is loud.
const AHEAD: f64 = 0.006;
/// Its loudness goes back at least this fast where the sound is soft again.
const LET_GO: f64 = 0.0025;
/// So many samples go by before it looks where it is going again.
const STRIDE: usize = 32;

/// How loud something may be for how loud it is.
#[derive(Clone, Copy, PartialEq)]
struct Curve {
    /// Threshold and knee in decibels, and the ratio.
    of: [f32; 3],
    threshold: f64,
    /// How sharp the knee is.
    bend: f64,
    /// Where the knee ends, and how loud that is, in decibels.
    end: f64,
    end_out: f64,
    slope: f64,
    /// What makes up for all that is taken away.
    makeup: f64,
}
impl Curve {
    fn new(of: [f32; 3]) -> Curve {
        let [threshold, knee, ratio] = of.map(f64::from);
        let slope = 1.0 / ratio.max(1.0);
        let mut c = Curve {
            of,
            threshold: from_db(threshold),
            bend: 1.0,
            end: threshold + knee,
            end_out: threshold,
            slope,
            makeup: 1.0,
        };
        // The bend with which the knee goes over into the slope behind it.
        let (mut low, mut high) = (0.1, 10_000.0);
        for _ in 0..24 {
            c.bend = f64::sqrt(low * high);
            let step = 0.01;
            let rise = to_db(c.knee(from_db(c.end))) - to_db(c.knee(from_db(c.end - step)));
            if rise / step < slope {
                high = c.bend;
            } else {
                low = c.bend;
            }
        }
        c.end_out = to_db(c.knee(from_db(c.end)));
        c.makeup = (1.0 / c.at(1.0).max(1e-9)).powf(0.6);
        c
    }
    fn knee(&self, x: f64) -> f64 {
        if x < self.threshold {
            return x;
        }
        self.threshold + (1.0 - (-self.bend * (x - self.threshold)).exp()) / self.bend
    }
    fn at(&self, x: f64) -> f64 {
        if to_db(x) < self.end {
            return self.knee(x);
        }
        from_db(self.end_out + self.slope * (to_db(x) - self.end))
    }
}
fn from_db(x: f64) -> f64 {
    10.0_f64.powf(x / 20.0)
}
fn to_db(x: f64) -> f64 {
    20.0 * x.max(1e-20).log10()
}

pub struct Compressor {
    curve: Curve,
    /// What came in last, one list for each channel.
    late: Vec<Vec<f32>>,
    at: usize,
    /// How much of the sound the detector would let through, and how much is let
    /// through now.
    seen: f64,
    gain: f64,
    /// How far behind it is at the most while it gets softer, in decibels.
    behind: f64,
    /// By how many decibels it makes the sound softer now.
    pub reduction: f32,
    quiet: usize,
}
impl Compressor {
    pub fn new() -> Compressor {
        Compressor {
            curve: Curve::new([-24.0, 30.0, 12.0]),
            late: Vec::new(),
            at: 0,
            seen: 1.0,
            gain: 1.0,
            behind: -1.0,
            reduction: 0.0,
            quiet: 0,
        }
    }
    pub fn rings(&self) -> bool {
        !self.late.is_empty()
    }
    pub fn weigh(&self) -> usize {
        self.late.iter().map(|l| l.len() * 4).sum()
    }
    pub fn render(&mut self, at: &At, from: &Block, params: &[Param], out: &mut Block) {
        let [threshold, knee, ratio, attack, release, ..] = params else {
            return out.rest();
        };
        let of = [threshold, knee, ratio].map(Param::value);
        if self.curve.of != of {
            self.curve = Curve::new(of);
        }
        let long = ((AHEAD * at.rate) as usize).max(1);
        if from.active {
            let was = self.late.first().cloned();
            self.late
                .resize_with(from.count(), || was.clone().unwrap_or(vec![0.0; long]));
            self.quiet = 0;
        } else {
            self.quiet += at.frames;
        }
        let attack = f64::from(attack.value()).max(0.001) * at.rate;
        let release = f64::from(release.value()).max(0.001) * at.rate;
        let let_go = 1.0 - (-1.0 / (LET_GO * at.rate)).exp();
        out.open(self.late.len());
        let mut k = 0;
        while k < at.frames {
            let n = STRIDE.min(at.frames - k).min(long - self.at);
            // What is let through is seen on a curve, and followed there.
            let wanted = self.seen.clamp(0.0, 1.0).asin() / FRAC_PI_2;
            let grows = wanted > self.gain;
            let apart = to_db(self.gain) - to_db(wanted);
            let by = if grows {
                self.behind = -1.0;
                // From much to little it goes faster than from little to none.
                let x = (apart.clamp(-12.0, 0.0) + 12.0) / 4.0;
                let frames = release * through([0.09, 0.16, 0.42, 0.98], x).max(0.01);
                from_db(5.0 / frames)
            } else {
                self.behind = self.behind.max(apart);
                let most = self.behind.max(0.5);
                1.0 - (0.25 / most).powf(1.0 / attack)
            };
            let mut seen = self.seen;
            let mut gain = self.gain;
            let mut gains = [0.0_f32; STRIDE];
            for (j, g) in gains[..n].iter_mut().enumerate() {
                let loud = from
                    .channels()
                    .map(|c| c[k + j].abs())
                    .fold(0.0_f32, f32::max);
                let loud = f64::from(loud);
                let part = match loud < 0.0001 {
                    true => 1.0,
                    false => self.curve.at(loud) / loud,
                };
                let speed = if part > seen { let_go } else { 1.0 };
                seen = (seen + (part - seen) * speed).min(1.0);
                gain = match grows {
                    true => (gain * by).min(1.0),
                    false => gain + (wanted - gain) * by,
                };
                *g = ((FRAC_PI_2 * gain).sin() * self.curve.makeup) as f32;
            }
            self.seen = if seen.is_finite() { seen } else { 1.0 };
            self.gain = if gain.is_finite() {
                gain.max(1e-6)
            } else {
                1.0
            };
            for (i, (late, out)) in self.late.iter_mut().zip(out.channels_mut()).enumerate() {
                let from = from.channel(i).get(k..k + n).unwrap_or(&[]);
                let late = &mut late[self.at..self.at + n];
                let to = out[k..k + n].iter_mut().zip(&gains);
                to.zip(&*late).for_each(|((o, g), l)| *o = l * g);
                if from.is_empty() {
                    late.fill(0.0);
                } else {
                    late.copy_from_slice(from);
                }
            }
            self.at = (self.at + n) % long;
            k += n;
        }
        self.reduction = to_db((FRAC_PI_2 * self.gain).sin()).min(0.0) as f32;
        if self.quiet > long + at.frames {
            self.late.clear();
        }
    }
}
/// The value at `x` on a curve through four points at 0, 1, 2 and 3.
fn through(p: [f64; 4], x: f64) -> f64 {
    let of = |i: usize| {
        let others = (0..4).filter(|&j| j != i);
        others.fold(p[i], |v, j| v * (x - j as f64) / (i as f64 - j as f64))
    };
    (0..4).map(of).sum()
}
