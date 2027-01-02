//! Every sample becomes what a curve says for it.

use super::block::Block;
use std::f64::consts::PI;
use std::rc::Rc;

/// The curve is given in this many points for each half of a sample's range, or
/// more. New tones that are too high for the rate would come out as others, so
/// it can be applied at a higher rate.
const TAPS: usize = 32;

/// A filter that lets through the lower half, of which every other factor is
/// zero but for the middle one.
fn half_band() -> [f32; TAPS] {
    let mut out = [0.0; TAPS];
    for (i, v) in out.iter_mut().enumerate() {
        let x = i as f64 - TAPS as f64 / 2.0 + 0.5;
        let place = (i as f64 + 0.5) / TAPS as f64;
        let window = 0.42 - 0.5 * (2.0 * PI * place).cos() + 0.08 * (4.0 * PI * place).cos();
        *v = ((PI * x).sin() / (PI * x) * window) as f32;
    }
    let sum: f32 = out.iter().sum();
    out.map(|v| v / sum)
}

/// One step up to twice the rate and down again, for one channel.
#[derive(Clone)]
struct Step {
    up: Vec<f32>,
    /// The samples at even places on the way down, and those at odd places.
    even: Vec<f32>,
    odd: Vec<f32>,
}
impl Step {
    fn new() -> Step {
        Step {
            up: vec![0.0; TAPS],
            even: vec![0.0; TAPS / 2],
            odd: vec![0.0; TAPS],
        }
    }
    fn go_up(&mut self, from: &[f32], to: &mut Vec<f32>, by: &[f32; TAPS]) {
        self.up.extend_from_slice(from);
        to.clear();
        for w in self.up.windows(TAPS + 1).take(from.len()) {
            let between: f32 = w[1..].iter().zip(by).map(|(x, h)| x * h).sum();
            to.push(w[TAPS / 2]);
            to.push(between);
        }
        let n = self.up.len() - TAPS;
        self.up.drain(..n);
    }
    fn go_down(&mut self, from: &[f32], to: &mut Vec<f32>, by: &[f32; TAPS]) {
        let n = from.len() / 2;
        self.even.extend(from.iter().step_by(2));
        self.odd.extend(from.iter().skip(1).step_by(2));
        to.clear();
        for (w, even) in self.odd.windows(TAPS + 1).zip(&self.even).take(n) {
            let odd: f32 = w[..TAPS].iter().zip(by).map(|(x, h)| x * h).sum();
            to.push((even + odd) * 0.5);
        }
        self.even.drain(..n);
        self.odd.drain(..n);
    }
}

pub struct Shaper {
    pub curve: Option<Rc<[f32]>>,
    /// How many times the rate is doubled.
    pub doubled: usize,
    by: [f32; TAPS],
    steps: Vec<Vec<Step>>,
    work: [Vec<f32>; 2],
    quiet: usize,
}
impl Shaper {
    pub fn new() -> Shaper {
        Shaper {
            curve: None,
            doubled: 0,
            by: half_band(),
            steps: Vec::new(),
            work: Default::default(),
            quiet: 0,
        }
    }
    /// What it makes of silence.
    fn floor(&self) -> f32 {
        self.curve.as_deref().map_or(0.0, |c| shaped(c, 0.0))
    }
    /// It is heard though nothing comes in.
    pub fn rings(&self) -> bool {
        !self.steps.is_empty() || self.floor() != 0.0
    }
    pub fn render(&mut self, from: &Block, out: &mut Block) {
        let Some(curve) = self.curve.clone() else {
            return out.copy_from(from);
        };
        if from.silent && self.steps.is_empty() {
            let v = shaped(&curve, 0.0);
            if v == 0.0 {
                out.be_silent(from.count());
                out.active = from.active;
                return;
            }
            out.open(from.count());
            return out.channels_mut().for_each(|c| c.fill(v));
        }
        if self.doubled == 0 {
            self.steps.clear();
            out.open(from.count());
            for (to, from) in out.channels_mut().zip(from.channels()) {
                let to = to.iter_mut().zip(from);
                to.for_each(|(t, x)| *t = shaped(&curve, *x));
            }
            return;
        }
        let count = from.count().max(self.steps.len());
        self.steps.resize_with(count, || vec![Step::new(); 2]);
        self.quiet = if from.active {
            0
        } else {
            self.quiet + from.frames()
        };
        out.open(count);
        let [a, b] = &mut self.work;
        for (i, (to, steps)) in out.channels_mut().zip(&mut self.steps).enumerate() {
            a.clear();
            a.extend_from_slice(from.channel(i));
            a.resize(to.len(), 0.0);
            for s in &mut steps[..self.doubled] {
                s.go_up(a, b, &self.by);
                std::mem::swap(a, b);
            }
            a.iter_mut().for_each(|v| *v = shaped(&curve, *v));
            for s in steps[..self.doubled].iter_mut().rev() {
                s.go_down(a, b, &self.by);
                std::mem::swap(a, b);
            }
            to.iter_mut().zip(&*a).for_each(|(t, v)| *t = *v);
        }
        if self.quiet > TAPS * 4 {
            self.steps.clear();
        }
    }
    pub fn set_doubled(&mut self, doubled: usize) {
        self.doubled = doubled.min(2);
        self.steps.clear();
    }
}
#[inline]
fn shaped(curve: &[f32], x: f32) -> f32 {
    let Some((&last, _)) = curve.split_last() else {
        return x;
    };
    let at = (x + 1.0) * 0.5 * (curve.len() - 1) as f32;
    // What is no number is at neither end, and goes to the first point.
    if at.is_nan() || at <= 0.0 {
        return curve[0];
    }
    let i = at as usize;
    match (curve.get(i), curve.get(i + 1)) {
        (Some(a), Some(b)) => a + (b - a) * (at - i as f32),
        _ => last,
    }
}
