//! The sound of a room: every sample is heard again as the room answers it.
//!
//! The first few samples of the answer are added one by one, so that nothing
//! comes late. The rest is done in pieces by way of their spectra, in small
//! ones near the beginning and in large ones further on: a long answer costs
//! little more than a short one that way.

use super::block::{Block, Fit};
use super::fft::{Fft, Parts};
use super::source::Sound;
use std::rc::Rc;

/// The sizes of the pieces. The first is also how much is done one by one. A
/// piece begins as far into the answer as it is long, because its input has to
/// be complete before it can be used.
const SIZES: [usize; 3] = [64, 512, 4096];
const HEAD: usize = SIZES[0];
/// Twice the largest piece.
const RING: usize = SIZES[2] * 2;

/// The answer of a room in one channel, made ready.
struct Kernel {
    head: Vec<f32>,
    stages: Vec<Vec<Parts>>,
}
impl Kernel {
    fn new(all: &[f32], scale: f32, ffts: &[Fft]) -> Kernel {
        let head = all.iter().take(HEAD).map(|v| v * scale).collect();
        let mut stages = Vec::new();
        for (i, fft) in ffts.iter().enumerate() {
            let size = SIZES[i];
            let end = SIZES.get(i + 1).map_or(all.len(), |&e| e.min(all.len()));
            let part = all.get(size..end).unwrap_or(&[]);
            let pieces = part.chunks(size).map(|piece| {
                let mut p = Parts::new(size * 2);
                p.re.iter_mut().zip(piece).for_each(|(t, v)| *t = v * scale);
                fft.forward(&mut p);
                half(&mut p, size);
                p
            });
            stages.push(pieces.collect());
        }
        Kernel { head, stages }
    }
    fn weigh(&self) -> usize {
        let all = self.stages.iter().flatten();
        all.map(Parts::weigh).sum::<usize>() + HEAD * 4
    }
}
/// The other half of the spectrum of something real is the same turned around.
fn half(p: &mut Parts, size: usize) {
    for part in [&mut p.re, &mut p.im] {
        part.truncate(size + 1);
        part.shrink_to_fit();
    }
}

#[derive(Clone)]
struct Stage {
    /// What has come in since the last piece.
    input: Vec<f32>,
    /// The spectra of the last pieces, `next` being the oldest.
    past: Vec<Parts>,
    next: usize,
}
/// One channel going through one kernel.
#[derive(Clone)]
struct Line {
    kernel: Rc<Kernel>,
    /// The last samples, and after them those that are being worked on.
    recent: Vec<f32>,
    stages: Vec<Stage>,
    /// What is yet to come out, from `at` on.
    ahead: Vec<f32>,
    at: usize,
}
impl Line {
    fn new(kernel: Rc<Kernel>) -> Line {
        let stages = kernel.stages.iter().zip(SIZES).map(|(all, size)| Stage {
            input: vec![0.0; if all.is_empty() { 0 } else { size }],
            past: vec![Parts::new(size + 1); all.len()],
            next: 0,
        });
        Line {
            recent: vec![0.0; HEAD * 2],
            stages: stages.collect(),
            ahead: vec![0.0; RING],
            at: 0,
            kernel,
        }
    }
    fn weigh(&self) -> usize {
        let past = self.stages.iter().flat_map(|s| &s.past);
        past.map(Parts::weigh).sum::<usize>() + RING * 4
    }
    /// Adds what comes out to `out`. An empty `from` is silence.
    fn run(&mut self, from: &[f32], out: &mut [f32], ffts: &[Fft], work: &mut Parts) {
        let mut done = 0;
        while done < out.len() {
            let n = (out.len() - done).min(HEAD - self.at % HEAD);
            let out = &mut out[done..done + n];
            let new = &mut self.recent[HEAD..HEAD + n];
            match from.get(done..done + n) {
                Some(from) => new.copy_from_slice(from),
                None => new.fill(0.0),
            }
            for (j, h) in self.kernel.head.iter().enumerate() {
                let past = &self.recent[HEAD - j..HEAD - j + n];
                out.iter_mut().zip(past).for_each(|(o, x)| *o += h * x);
            }
            let ring = self.at % RING;
            let ahead = &mut self.ahead[ring..ring + n];
            out.iter_mut().zip(ahead.iter()).for_each(|(o, a)| *o += a);
            ahead.fill(0.0);
            for s in self.stages.iter_mut().filter(|s| !s.input.is_empty()) {
                let place = self.at % s.input.len();
                s.input[place..place + n].copy_from_slice(&self.recent[HEAD..HEAD + n]);
            }
            self.recent.copy_within(n..HEAD + n, 0);
            self.at += n;
            done += n;
            if self.at % HEAD == 0 {
                self.advance(ffts, work);
            }
        }
    }
    /// Works on the pieces that have become complete.
    fn advance(&mut self, ffts: &[Fft], work: &mut Parts) {
        let all = self.stages.iter_mut().zip(&self.kernel.stages).zip(ffts);
        for ((s, kernel), fft) in all {
            let size = s.input.len();
            if size == 0 || self.at % size != 0 {
                continue;
            }
            for part in [&mut work.re, &mut work.im] {
                part.clear();
                part.resize(size * 2, 0.0);
            }
            work.re[..size].copy_from_slice(&s.input);
            fft.forward(work);
            let count = s.past.len();
            let newest = s.next;
            let slot = &mut s.past[newest];
            slot.re.copy_from_slice(&work.re[..=size]);
            slot.im.copy_from_slice(&work.im[..=size]);
            s.next = (newest + 1) % count;
            work.re.truncate(size + 1);
            work.im.truncate(size + 1);
            work.clear();
            for (k, h) in kernel.iter().enumerate() {
                work.add_products(&s.past[(newest + count - k) % count], h);
            }
            work.re.resize(size * 2, 0.0);
            work.im.resize(size * 2, 0.0);
            for i in 1..size {
                (work.re[size * 2 - i], work.im[size * 2 - i]) = (work.re[i], -work.im[i]);
            }
            fft.back(work);
            let by = 1.0 / (size * 2) as f32;
            let start = self.at % RING;
            // Every size divides the ring, but the two halves may lie on both
            // sides of its end.
            for (i, half) in work.re.chunks_exact(size).enumerate() {
                let from = (start + i * size) % RING;
                let to = &mut self.ahead[from..from + size];
                to.iter_mut().zip(half).for_each(|(t, v)| *t += v * by);
            }
        }
        // Only its remainders count, and this divides by all of them.
        self.at %= RING;
    }
}

#[derive(Default)]
pub struct Convolver {
    /// The next room is made about as loud as no room.
    pub normal: bool,
    kernels: Vec<Rc<Kernel>>,
    ffts: Vec<Fft>,
    work: Parts,
    long: usize,
    /// One for each way from a channel to a channel.
    lines: Vec<Line>,
    /// How many channels come in, for as long as something of them is heard.
    count: usize,
    quiet: usize,
}
impl Convolver {
    pub fn set(&mut self, sound: Option<&Sound>) {
        *self = Convolver {
            normal: self.normal,
            ..Convolver::default()
        };
        let Some(sound) = sound.filter(|s| s.len() > 0) else {
            return;
        };
        let scale = if self.normal { loudness(sound) } else { 1.0 };
        let large = SIZES.iter().take_while(|&&s| s < sound.len());
        self.ffts = large.map(|s| Fft::new(s * 2)).collect();
        let kernel = |c: &Rc<[f32]>| Rc::new(Kernel::new(c, scale, &self.ffts));
        self.kernels = sound.channels.iter().map(kernel).collect();
        self.long = sound.len();
    }
    pub fn weigh(&self) -> usize {
        let kernels: usize = self.kernels.iter().map(|k| k.weigh()).sum();
        kernels + self.lines.iter().map(Line::weigh).sum::<usize>()
    }
    pub fn rings(&self) -> bool {
        self.count > 0
    }
    pub fn render(&mut self, from: &Block, fit: Fit, out: &mut Block) {
        if self.kernels.is_empty() {
            return match from.active {
                true => out.be_silent(1),
                false => out.rest(),
            };
        }
        let answers = self.kernels.len();
        let need = from.count().min(2);
        if from.active && need > self.count {
            // What one channel has left behind is heard from both, if it stood
            // for both.
            let old = std::mem::take(&mut self.lines);
            // From which channel, by which kernel.
            let ways: &[(usize, usize)] = match (need, answers) {
                (1, 1) => &[(0, 0)],
                (1, 2) => &[(0, 0), (0, 1)],
                (_, 1) => &[(0, 0), (1, 0)],
                (_, 2) => &[(0, 0), (1, 1)],
                _ => &[(0, 0), (0, 1), (1, 2), (1, 3)],
            };
            for &(from, k) in ways {
                let same = |l: &&Line| Rc::ptr_eq(&l.kernel, &self.kernels[k]);
                let is_new = fit == Fit::Discrete && from > 0 && answers != 2;
                let line = old.iter().find(same).filter(|_| !is_new).cloned();
                let line = line.unwrap_or_else(|| Line::new(self.kernels[k].clone()));
                self.lines.push(line);
            }
            self.count = need;
        }
        self.quiet = match from.active && !from.silent {
            true => 0,
            false => self.quiet + out.frames(),
        };
        let count = if answers == 1 { self.count } else { 2 };
        out.begin(count);
        let pairs = self.lines.len() == 4;
        for (i, line) in self.lines.iter_mut().enumerate() {
            let (input, output) = match pairs {
                true => (i / 2, i % 2),
                false => (if self.count == 1 { 0 } else { i }, i),
            };
            // One channel stands for both, or nothing comes in from the other.
            let input = match fit {
                Fit::Speakers => input.min(from.count() - 1),
                Fit::Discrete => input,
            };
            let input = match from.silent {
                true => &[][..],
                false => from.channel(input),
            };
            line.run(input, out.channel_mut(output), &self.ffts, &mut self.work);
        }
        if !from.active && self.quiet > self.long + out.frames() {
            self.lines.clear();
            self.count = 0;
        }
    }
}
/// By how much an answer is made softer or louder, so that all rooms are about
/// as loud as no room.
fn loudness(s: &Sound) -> f32 {
    let all: f64 = s
        .channels
        .iter()
        .flat_map(|c| c.iter())
        .map(|&v| f64::from(v) * f64::from(v))
        .sum();
    let power = (all / (s.channels.len() * s.len()) as f64).sqrt();
    let power = if power.is_finite() { power } else { 0.0 }.max(0.000125);
    let mut scale = 0.00125 / power * 44100.0 / s.rate;
    if s.channels.len() == 4 {
        // Two ways lead to each side.
        scale *= 0.5;
    }
    scale as f32
}
