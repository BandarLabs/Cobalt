//! What makes sound out of nothing or out of a buffer: when it begins and ends,
//! and which samples of the buffer it plays.

use super::block::Block;
use super::graph::At;
use super::param::{frame_at, Param};
use std::rc::Rc;

/// Samples that do not change any more, as many for each channel.
#[derive(Debug, Default)]
pub struct Sound {
    pub rate: f64,
    pub channels: Vec<Rc<[f32]>>,
}
impl Sound {
    pub fn len(&self) -> usize {
        self.channels.first().map_or(0, |c| c.len())
    }
    /// Its part of the memory that it shares with others.
    pub fn weigh(&self) -> usize {
        let all = self.channels.iter();
        all.map(|c| c.len() * 4 / Rc::strong_count(c)).sum()
    }
}

/// When a source is to be heard.
#[derive(Default, Debug)]
pub struct Span {
    pub start: Option<f64>,
    pub stop: Option<f64>,
    /// It has come to its end, and nothing makes it begin again.
    pub over: bool,
}
/// The part of a block in which a source is heard.
pub struct Heard {
    pub from: usize,
    pub to: usize,
    /// How long after its start the first of these frames is, in seconds, if it
    /// begins in this block.
    pub late: Option<f64>,
    /// It ends in this block.
    pub ends: bool,
}
impl Span {
    /// The frame it begins with, while it has one yet to come or is heard.
    pub fn begins(&self, rate: f64) -> Option<u64> {
        let start = self.start.filter(|_| !self.over)?;
        let stop = self.stop.map_or(u64::MAX, |t| frame_at(t, rate));
        Some(frame_at(start, rate).min(stop))
    }
    /// `None` when there is nothing to do in this block.
    pub fn heard(&self, at: &At) -> Option<Heard> {
        let start = self.start.filter(|_| !self.over)?;
        let (first, last) = (at.frame, at.frame + at.frames as u64);
        let (from, to) = (
            frame_at(start, at.rate),
            self.stop.map_or(u64::MAX, |t| frame_at(t, at.rate)),
        );
        if from >= last && to >= last {
            return None;
        }
        let place = |f: u64| f.clamp(first, last).saturating_sub(first) as usize;
        let late = (from >= first).then(|| {
            let late = from as f64 / at.rate - start;
            // Times that a script works out are a little off.
            if late * at.rate < 1e-6 {
                0.0
            } else {
                late
            }
        });
        Some(Heard {
            from: place(from).min(place(to)),
            to: place(to),
            late,
            ends: to <= last,
        })
    }
}

/// A source that gives one value.
pub fn constant(at: &At, span: &mut Span, offset: &Param, out: &mut Block) {
    let Some(h) = span.heard(at) else {
        return out.rest();
    };
    span.over = h.ends;
    if h.from >= h.to {
        return out.rest();
    }
    out.begin(1);
    let to = &mut out.channel_mut(0)[h.from..h.to];
    to.iter_mut()
        .zip(offset.each().skip(h.from))
        .for_each(|(t, v)| *t = v);
}

/// A source that plays a buffer. Places in it are in frames of its own.
#[derive(Default)]
pub struct Player {
    pub sound: Option<Rc<Sound>>,
    pub looped: bool,
    /// In seconds.
    pub loop_start: f64,
    pub loop_end: f64,
    pub offset: f64,
    pub long: Option<f64>,
    /// It has been given a buffer once, and takes no other.
    pub was_set: bool,
    place: f64,
    /// How much of the buffer was heard so far, whichever way it went.
    heard: f64,
    begun: bool,
    in_loop: bool,
}
impl Player {
    pub fn render(&mut self, at: &At, span: &mut Span, params: &[Param], out: &mut Block) {
        let Some(sound) = self.sound.clone() else {
            // One that was started without a buffer has nothing to wait for.
            span.over |= span.start.is_some();
            return out.rest();
        };
        let Some(h) = span.heard(at) else {
            return out.rest();
        };
        let len = sound.len() as f64;
        let ratio = sound.rate / at.rate;
        let of = |i: usize| f64::from(params.get(i).map_or(0.0, Param::value));
        let step = of(0) * (of(1) / 1200.0).exp2() * ratio;
        let step = if step.is_finite() { step } else { 0.0 };
        let step = near(step, 1e-9);
        if !std::mem::replace(&mut self.begun, true) {
            let offset = (self.offset * sound.rate).max(0.0);
            // A buffer that came late plays from where it would have begun.
            let late = h.late.unwrap_or(0.0) * at.rate;
            self.place = near(offset.min(len), 1e-6) + late * step;
            self.heard = late * step.abs();
        }
        let most = self.long.map_or(f64::INFINITY, |l| l * sound.rate);
        let (mut lo, mut hi) = (0.0, len);
        let looped = self.looped && len > 0.0;
        if looped && self.loop_end > 0.0 {
            let start = self.loop_start.max(0.0) * sound.rate;
            let end = (self.loop_end * sound.rate).min(len);
            if start < end {
                (lo, hi) = (near(start, 1e-6), near(end, 1e-6));
            }
        }
        out.begin(sound.channels.len());
        let mut k = h.from;
        while k < h.to {
            let left = most - self.heard;
            if left <= 1e-6 || (!looped && self.is_past(step, len)) {
                span.over = true;
                break;
            }
            if looped {
                self.in_loop |= match step >= 0.0 {
                    true => self.place >= lo,
                    false => self.place < hi,
                };
                if self.in_loop && !(lo..hi).contains(&self.place) {
                    self.place = lo + (self.place - lo).rem_euclid(hi - lo);
                    if self.place >= hi {
                        self.place = lo;
                    }
                }
            }
            // So many samples can be read in one go.
            let room = (h.to - k) as f64;
            let end = if looped { hi } else { len };
            let begin = match looped {
                true if self.in_loop => lo,
                // From behind the loop it goes back as far as its end.
                true => hi,
                false => 0.0,
            };
            let mut n = if step > 0.0 {
                ((end - self.place) / step).ceil()
            } else if step < 0.0 {
                ((self.place - begin) / -step).floor() + 1.0
            } else {
                room
            };
            if step != 0.0 {
                n = n.min((left / step.abs() - 1e-6).ceil());
            }
            let n = n.clamp(1.0, room) as usize;
            let edge = (looped && self.in_loop).then_some((lo as usize, hi.ceil() as usize));
            for (to, from) in out.channels_mut().zip(&sound.channels) {
                read(from, self.place, step, edge, &mut to[k..k + n]);
            }
            self.place = near(self.place + step * n as f64, 1e-9);
            self.heard += step.abs() * n as f64;
            k += n;
        }
        // It is over in the block that its last sample is in.
        let is_done = most - self.heard <= 1e-6 || (!looped && self.is_past(step, len));
        span.over |= is_done || h.ends;
        if h.from >= h.to {
            out.rest();
        }
    }
    fn is_past(&self, step: f64, len: f64) -> bool {
        match step >= 0.0 {
            true => self.place >= len,
            false => self.place < 0.0,
        }
    }
}
/// A whole number, if it is so near to one.
fn near(x: f64, by: f64) -> f64 {
    let r = x.round();
    if (x - r).abs() < by {
        r
    } else {
        x
    }
}
/// Reads samples from a place onwards. Between two samples of the buffer it
/// takes some of each. `edge` is where a loop begins and ends.
fn read(from: &[f32], place: f64, step: f64, edge: Option<(usize, usize)>, to: &mut [f32]) {
    if step == 1.0 && place.fract() == 0.0 && place >= 0.0 {
        let at = (place as usize).min(from.len());
        let n = to.len().min(from.len() - at);
        to[..n].copy_from_slice(&from[at..at + n]);
        return;
    }
    let end = edge.map_or(from.len(), |e| e.1.min(from.len()));
    let sample = |i: usize| from.get(i).copied().unwrap_or(0.0);
    for (j, v) in to.iter_mut().enumerate() {
        let x = (place + step * j as f64).max(0.0);
        let i = x as usize;
        let part = (x - i as f64) as f32;
        let a = sample(i);
        *v = if part == 0.0 {
            a
        } else if i + 1 < end {
            a + (sample(i + 1) - a) * part
        } else if let Some((start, _)) = edge {
            a + (sample(start) - a) * part
        } else if i > 0 && i < from.len() {
            // Behind the last sample it goes on the way it went before that.
            a + (a - sample(i - 1)) * part
        } else {
            a
        };
    }
}
