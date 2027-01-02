//! Periodic waves, and the source that plays them.
//!
//! A wave is a sum of sines. Those that are too high for the rate of the
//! samples would come out as other tones, so they are left out: for every
//! number of partials there is a table of its own, made when it is first needed.

use super::block::Block;
use super::fft::{Fft, Parts};
use super::graph::At;
use super::param::Param;
use super::source::Span;
use std::cell::RefCell;
use std::f64::consts::{PI, TAU};
use std::rc::Rc;

/// So many partials are kept of a wave. The highest of them is above what can
/// be heard for every tone that can be heard.
pub const MOST_PARTIALS: usize = 4096;
/// The tables of a wave at the most. A tone that glides goes through many.
const MOST_TABLES: usize = 48;

pub struct Wave {
    /// How much there is of the cosine and the sine of each partial. The first
    /// is for what does not move, and is always zero.
    real: Vec<f32>,
    imag: Vec<f32>,
    scale: f32,
    tables: RefCell<Vec<(usize, Rc<[f32]>)>>,
}
impl Wave {
    pub fn new(real: Vec<f32>, imag: Vec<f32>, normal: bool) -> Wave {
        let mut w = Wave {
            real,
            imag,
            scale: 1.0,
            tables: RefCell::default(),
        };
        for part in [&mut w.real, &mut w.imag] {
            part.truncate(MOST_PARTIALS + 1);
            part.iter_mut().take(1).for_each(|v| *v = 0.0);
        }
        if normal {
            let all = w.make(w.partials());
            let most = all.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
            if most > 0.0 && most.is_finite() {
                w.scale = 1.0 / most;
            }
        }
        w
    }
    /// One of the shapes that every oscillator has.
    pub fn shape(kind: Shape) -> Wave {
        let n = 2048;
        let mut imag = vec![0.0; n + 1];
        for (n, v) in imag.iter_mut().enumerate().skip(1) {
            let x = n as f64;
            let odd = n % 2 == 1;
            *v = match kind {
                Shape::Square if odd => 4.0 / (x * PI),
                Shape::Saw => 2.0 / (x * PI) * if odd { 1.0 } else { -1.0 },
                Shape::Triangle if odd => {
                    8.0 / (x * x * PI * PI) * if n % 4 == 1 { 1.0 } else { -1.0 }
                }
                _ => 0.0,
            } as f32;
        }
        Wave::new(vec![0.0; n + 1], imag, true)
    }
    fn partials(&self) -> usize {
        self.real.len().saturating_sub(1)
    }
    pub fn weigh(&self) -> usize {
        let tables = self.tables.borrow();
        self.real.len() * 8 + tables.iter().map(|t| t.1.len() * 4).sum::<usize>()
    }
    fn make(&self, partials: usize) -> Rc<[f32]> {
        let size = (partials.max(1).next_power_of_two() * 8).clamp(2048, 16384);
        let fft = Fft::new(size);
        let mut p = Parts::new(size);
        let n = partials.min(self.partials()).min(size / 2 - 1);
        p.re[..=n].copy_from_slice(&self.real[..=n]);
        p.im[..=n].copy_from_slice(&self.imag[..=n]);
        fft.forward(&mut p);
        p.re.iter().map(|v| v * self.scale).collect()
    }
    /// The table for a tone that has room for so many partials.
    fn table(&self, room: usize) -> Rc<[f32]> {
        let room = room.min(self.partials());
        // High tones have few, and each of those counts. Of many a few may be
        // missing that nobody can hear.
        let n = if room <= 32 || room == self.partials() {
            room
        } else {
            let step = 1 << (usize::BITS - room.leading_zeros() - 5);
            room - room % step
        };
        let mut all = self.tables.borrow_mut();
        if let Some(i) = all.iter().position(|t| t.0 == n) {
            return all[i].1.clone();
        }
        let table = self.make(n);
        if all.len() >= MOST_TABLES {
            all.remove(0);
        }
        all.push((n, table.clone()));
        table
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    Square,
    Saw,
    Triangle,
}

pub enum Tone {
    /// It needs no table.
    Sine,
    Wave(Rc<Wave>),
}
pub struct Player {
    pub tone: Tone,
    /// Where in the wave it is, from 0 to 1.
    phase: f64,
}
impl Default for Player {
    fn default() -> Self {
        Player {
            tone: Tone::Sine,
            phase: 0.0,
        }
    }
}
/// How far the tone goes in a frame, for a frequency and a detune in cents.
fn step(frequency: f32, detune: f32, rate: f64) -> f64 {
    let f = f64::from(frequency);
    let f = match detune == 0.0 {
        true => f,
        false => f * (f64::from(detune) / 1200.0).exp2(),
    };
    (f / rate).clamp(-0.5, 0.5)
}
impl Player {
    pub fn render(
        &mut self,
        at: &At,
        span: &mut Span,
        params: &[Param],
        is_heard: bool,
        out: &mut Block,
    ) {
        let (Some(h), [frequency, detune, ..]) = (span.heard(at), params) else {
            return out.rest();
        };
        span.over = h.ends;
        if h.from >= h.to {
            return out.rest();
        }
        let still = match (frequency.constant(), detune.constant()) {
            (Some(f), Some(d)) => Some(step(f, d, at.rate)),
            _ => None,
        };
        let n = h.to - h.from;
        if let Some(late) = h.late {
            let first = step(frequency.value(), detune.value(), at.rate);
            self.phase = late * at.rate * first;
        }
        if let (false, Some(step)) = (is_heard, still) {
            // Nobody listens, but it goes on.
            self.phase = (self.phase + step * n as f64).rem_euclid(1.0);
            out.be_silent(1);
            return;
        }
        out.begin(1);
        let to = &mut out.channel_mut(0)[h.from..h.to];
        match still {
            Some(step) => self.run(to, step),
            None => {
                let all = frequency.each().zip(detune.each()).skip(h.from);
                for (to, (f, d)) in to.chunks_mut(1).zip(all) {
                    self.run(to, step(f, d, at.rate));
                }
            }
        }
    }
    /// Some samples of a tone that stays as it is.
    fn run(&mut self, to: &mut [f32], step: f64) {
        let from = self.phase.rem_euclid(1.0);
        self.phase = (from + step * to.len() as f64).rem_euclid(1.0);
        if step.abs() >= 0.5 {
            // Not even the first partial has room.
            return to.fill(0.0);
        }
        match &self.tone {
            Tone::Sine => {
                for (j, v) in to.iter_mut().enumerate() {
                    *v = sine(from + step * j as f64);
                }
            }
            Tone::Wave(w) => {
                let room = match step == 0.0 {
                    true => MOST_PARTIALS,
                    // One that is exactly at the edge is out.
                    false => ((0.5 / step.abs()).ceil() - 1.0).min(1e6) as usize,
                };
                let table = w.table(room);
                let size = table.len();
                let mask = size - 1;
                for (j, v) in to.iter_mut().enumerate() {
                    let x = (from + step * j as f64).rem_euclid(1.0) * size as f64;
                    let i = x as usize;
                    let t = (x - i as f64) as f32;
                    let of = |k: usize| table[(i + k) & mask];
                    *v = between([of(mask), of(0), of(1), of(2)], t);
                }
            }
        }
    }
}
/// The value at `t` between the second and the third of four samples, on a curve
/// through all of them.
#[inline]
pub fn between([a, b, c, d]: [f32; 4], t: f32) -> f32 {
    let one = (d - a) * (1.0 / 6.0) + (b - c) * 0.5;
    let two = (a + c) * 0.5 - b;
    let three = c - b - one - two;
    ((one * t + two) * t + three) * t + b
}
/// The sine of so many full turns.
#[inline]
fn sine(turns: f64) -> f32 {
    ((turns - turns.floor()) * TAU).sin() as f32
}
