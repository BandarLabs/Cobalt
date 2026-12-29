//! Shows a page what is heard, as a wave and as a spectrum.

use super::block::{Block, Fit};
use super::fft::{Fft, Parts};
use std::f64::consts::PI;

/// The longest piece of sound that is looked at in one go.
pub const LARGEST: usize = 32768;

pub struct Analyser {
    pub size: usize,
    pub least: f64,
    pub most: f64,
    pub smooth: f64,
    /// The last samples, one after the other round and round.
    past: Vec<f32>,
    at: usize,
    /// Nothing but silence is in it.
    empty: usize,
    one: Block,
    spectrum: Vec<f32>,
    /// The frame that the spectrum is of.
    seen: Option<u64>,
    fft: Option<Fft>,
}
impl Analyser {
    pub fn new(frames: usize) -> Analyser {
        Analyser {
            size: 2048,
            least: -100.0,
            most: -30.0,
            smooth: 0.8,
            past: Vec::new(),
            at: 0,
            empty: LARGEST,
            one: Block::new(frames),
            spectrum: Vec::new(),
            seen: None,
            fft: None,
        }
    }
    pub fn weigh(&self) -> usize {
        let fft = self.fft.as_ref().map_or(0, Fft::weigh);
        (self.past.len() + self.spectrum.len()) * 4 + fft + self.one.weigh()
    }
    pub fn set_size(&mut self, size: usize) {
        self.size = size;
        self.spectrum = Vec::new();
        (self.seen, self.fft) = (None, None);
    }
    /// What it has kept is not all silence yet.
    pub fn rings(&self) -> bool {
        self.empty < LARGEST
    }
    pub fn hear(&mut self, from: &Block) {
        let frames = from.frames();
        self.empty = match from.silent {
            true => self.empty.saturating_add(frames),
            false => 0,
        };
        if self.empty >= LARGEST + frames {
            // What is there is silent already.
            self.past = Vec::new();
            return;
        }
        self.past.resize(LARGEST, 0.0);
        self.one.be_silent(1);
        self.one.add(from, Fit::Speakers);
        let new = self.one.channel(0);
        let new = &new[new.len().saturating_sub(LARGEST)..];
        let (first, rest) = new.split_at(new.len().min(LARGEST - self.at));
        self.past[self.at..self.at + first.len()].copy_from_slice(first);
        self.past[..rest.len()].copy_from_slice(rest);
        self.at = (self.at + new.len()) % LARGEST;
    }
    /// The last samples, the oldest first.
    pub fn wave(&self) -> impl Iterator<Item = f32> + '_ {
        let from = self.at + LARGEST - self.size;
        (0..self.size).map(move |i| {
            let i = (from + i) % LARGEST;
            self.past.get(i).copied().unwrap_or(0.0)
        })
    }
    /// How loud each part of the spectrum is, in decibels.
    pub fn loudness(&mut self, frame: u64) -> impl Iterator<Item = f32> + '_ {
        if self.seen != Some(frame) {
            self.seen = Some(frame);
            self.look();
        }
        self.spectrum.iter().map(|v| 20.0 * v.log10())
    }
    fn look(&mut self) {
        let n = self.size;
        let mut p = Parts::new(n);
        for (i, (to, v)) in p.re.iter_mut().zip(self.wave()).enumerate() {
            let x = 2.0 * PI * i as f64 / n as f64;
            let window = 0.42 - 0.5 * x.cos() + 0.08 * (2.0 * x).cos();
            *to = v * window as f32;
        }
        let fft = self.fft.get_or_insert_with(|| Fft::new(n));
        fft.forward(&mut p);
        self.spectrum.resize(n / 2, 0.0);
        let old = self.smooth as f32;
        let all = self.spectrum.iter_mut().zip(p.re.iter().zip(&p.im));
        for (s, (re, im)) in all {
            let new = old * *s + (1.0 - old) * re.hypot(*im) / n as f32;
            *s = if new.is_finite() { new } else { 0.0 };
        }
    }
}
