//! Sound that comes out later than it came in.

use super::block::{Block, Fit};
use super::graph::At;
use super::param::Param;

/// The longest delay there may be, in seconds.
pub const LONGEST: f64 = 180.0;

pub struct Delay {
    pub longest: f64,
    /// The last frames of each channel. A place in it is a frame's number modulo
    /// its length, which is a power of two.
    lines: Vec<Vec<f32>>,
    /// The frame that is written next, counted from when it was last silent.
    at: u64,
    /// For how many frames nothing has come in.
    quiet: u64,
    /// The input in as many channels as there are lines.
    wide: Block,
    /// It hears itself, so its output is made before its input is there.
    pub looped: bool,
}
impl Delay {
    pub fn new(longest: f64, frames: usize) -> Delay {
        Delay {
            longest,
            lines: Vec::new(),
            at: 0,
            quiet: 0,
            wide: Block::new(frames),
            looped: false,
        }
    }
    pub fn weigh(&self) -> usize {
        self.lines.iter().map(|l| l.len() * 4).sum::<usize>() + self.wide.weigh()
    }
    /// There is something in it that is yet to come out.
    pub fn holds(&self) -> bool {
        !self.lines.is_empty()
    }
    fn most(&self, at: &At) -> usize {
        (self.longest * at.rate).ceil() as usize + at.frames + 2
    }
    /// Takes in a block. `room` is how many bytes more it may need.
    pub fn write(&mut self, at: &At, from: &Block, fit: Fit, room: usize) {
        if !from.active && self.lines.is_empty() {
            return;
        }
        let need = (self.at + at.frames as u64 + 1).min(self.most(at) as u64) as usize;
        let need = need.next_power_of_two();
        let old = self.lines.first().map_or(0, Vec::len);
        let count = self.lines.len().max(from.count());
        if need > old || count > self.lines.len() {
            let size = need.max(old);
            if (size * count).saturating_sub(old * self.lines.len()) * 4 > room {
                // There is no memory for it, so that nothing is heard.
                return self.end();
            }
            if size > old {
                for line in &mut self.lines {
                    let mut new = vec![0.0; size];
                    let kept = (old as u64).min(self.at);
                    for f in self.at - kept..self.at {
                        new[f as usize & (size - 1)] = line[f as usize & (old - 1)];
                    }
                    *line = new;
                }
            }
            let was = self.lines.len();
            while self.lines.len() < count {
                // One channel that becomes two is heard from both.
                let same = was == 1 && self.lines.len() == 1 && fit == Fit::Speakers;
                let line = match self
                    .lines
                    .first()
                    .filter(|_| same && matches!(count, 2 | 4))
                {
                    Some(first) => first.clone(),
                    None => vec![0.0; size],
                };
                self.lines.push(line);
            }
        }
        self.wide.be_silent(count);
        self.wide.add(from, fit);
        for (line, from) in self.lines.iter_mut().zip(self.wide.channels()) {
            let start = self.at as usize & (line.len() - 1);
            let first = from.len().min(line.len() - start);
            line[start..start + first].copy_from_slice(&from[..first]);
            let rest = from.len() - first;
            line[..rest].copy_from_slice(&from[first..]);
        }
        self.at += at.frames as u64;
        self.quiet = match from.active && !from.silent {
            true => 0,
            false => self.quiet + at.frames as u64,
        };
        if !from.active && self.quiet > self.most(at) as u64 {
            self.end();
        }
    }
    fn end(&mut self) {
        self.lines = Vec::new();
        (self.at, self.quiet) = (0, 0);
    }
    /// Gives the block that belongs to the last one written, or to the one that
    /// is written after this.
    pub fn read(&mut self, at: &At, time: &Param, fed: bool, out: &mut Block) {
        let Some(size) = self.lines.first().map(Vec::len) else {
            return match fed {
                true => out.be_silent(1),
                false => out.rest(),
            };
        };
        let least = if self.looped { at.frames as f64 } else { 0.0 };
        let long = |t: f32| (f64::from(t) * at.rate).clamp(least, self.longest * at.rate);
        // The frame that the first sample would have without a delay.
        let first = match self.looped {
            true => self.at as i64,
            false => self.at as i64 - at.frames as i64,
        };
        let shortest = time.each().take(at.frames).map(long).fold(0.0, f64::max);
        if !fed && self.quiet as f64 > shortest + at.frames as f64 {
            return out.rest();
        }
        // Until the first of it comes out nothing tells how many channels it has.
        let nearest = time.each().take(at.frames).map(long);
        let nearest = nearest.fold(f64::INFINITY, f64::min);
        if ((first + at.frames as i64 - 1) as f64) < nearest.floor() {
            return out.be_silent(1);
        }
        out.open(self.lines.len());
        let mask = size - 1;
        let oldest = (self.at as i64 - size as i64).max(0);
        let newest = self.at as i64;
        for (line, out) in self.lines.iter().zip(out.channels_mut()) {
            let get = |f: i64| match f >= oldest && f < newest {
                true => line[f as usize & mask],
                false => 0.0,
            };
            if let Some(t) = time.constant() {
                let long = near(long(t));
                let whole = long.floor();
                let part = (long - whole) as f32;
                for (k, v) in out.iter_mut().enumerate() {
                    let f = first + k as i64 - whole as i64;
                    let a = get(f);
                    *v = if part == 0.0 {
                        a
                    } else {
                        a + (get(f - 1) - a) * part
                    };
                }
            } else {
                for ((k, v), t) in out.iter_mut().enumerate().zip(time.each()) {
                    let long = near(long(t));
                    let part = long.fract() as f32;
                    let f = first + k as i64 - long as i64;
                    let a = get(f);
                    *v = a + (get(f - 1) - a) * part;
                }
            }
        }
    }
}
/// A delay that was worked out from a number of frames is that many.
fn near(x: f64) -> f64 {
    let r = x.round();
    if (x - r).abs() < 1e-3 {
        r
    } else {
        x
    }
}
