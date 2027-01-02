//! Sound on its way from one graph to others, whose blocks and rates may be
//! different ones.

use super::block::Block;
use super::graph::At;
use super::resample::Stream;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// So many frames are kept for those who come later.
const LONG: usize = 1 << 14;
const MASK: u64 = LONG as u64 - 1;
/// After so many blocks without anything new it has come to rest.
const PATIENCE: u32 = 64;

/// What one graph gives.
pub struct Feed {
    rate: f64,
    /// One ring for each channel, all as long as each other.
    channels: Vec<Vec<f32>>,
    /// So many frames have come so far.
    written: u64,
}
impl Feed {
    pub fn new(rate: f64) -> Rc<RefCell<Feed>> {
        Rc::new(RefCell::new(Feed {
            rate,
            channels: Vec::new(),
            written: 0,
        }))
    }
    pub fn add(&mut self, from: &Block) {
        if self.channels.len() != from.count() {
            // Whoever is behind hears a channel that is new as it was: silent.
            self.channels.resize_with(from.count(), || vec![0.0; LONG]);
        }
        let start = (self.written & MASK) as usize;
        for (to, from) in self.channels.iter_mut().zip(from.channels()) {
            let from = &from[..from.len().min(LONG)];
            let (a, b) = from.split_at(from.len().min(LONG - start));
            to[start..start + a.len()].copy_from_slice(a);
            to[..b.len()].copy_from_slice(b);
        }
        self.written += from.frames() as u64;
    }
    pub fn weigh(&self) -> usize {
        self.channels.len() * LONG * 4
    }
}

/// Whether what a feed gives is let through. Those who were given the same
/// track share it.
pub struct Gate {
    pub open: Cell<bool>,
    pub over: Cell<bool>,
}
/// One who hears a feed.
pub struct Tap {
    feed: Rc<RefCell<Feed>>,
    pub gate: Rc<Gate>,
    /// The frame it hears next.
    at: u64,
    stream: Stream,
    channels: usize,
    /// So many blocks nothing new has come for.
    waited: u32,
}
impl Tap {
    pub fn new(feed: Rc<RefCell<Feed>>, gate: Rc<Gate>, rate: f64) -> Tap {
        let (at, from) = (feed.borrow().written, feed.borrow().rate);
        Tap {
            feed,
            gate,
            at,
            stream: Stream::new(from, rate, 1),
            channels: 1,
            waited: 0,
        }
    }
    /// There is something in the feed that it has not heard.
    pub fn is_fed(&self) -> bool {
        !self.gate.over.get() && self.feed.borrow().written > self.at
    }
    pub fn render(&mut self, at: &At, out: &mut Block) {
        if self.gate.over.get() {
            return out.rest();
        }
        let feed = self.feed.borrow();
        let count = feed.channels.len().max(1);
        if count != self.channels {
            self.stream = Stream::new(feed.rate, at.rate, count);
            self.channels = count;
        }
        let is_same = feed.rate == at.rate;
        let need = (at.frames as f64 * feed.rate / at.rate).ceil() as u64 + 1;
        let need = if is_same { at.frames as u64 } else { need };
        // Whoever is far behind was not there for a while.
        let far = need.max(LONG as u64 / 2).min(LONG as u64);
        if feed.written.saturating_sub(self.at) > far {
            self.at = feed.written - need.min(far);
        }
        if feed.written.saturating_sub(self.at) < need {
            self.waited += 1;
            if self.waited > PATIENCE {
                // The little that is left of it would keep it awake.
                (self.at, self.waited) = (feed.written, 0);
            }
            return out.be_silent(count);
        }
        self.waited = 0;
        out.begin(count);
        if is_same {
            for (to, from) in out.channels_mut().zip(&feed.channels) {
                let from = from.iter().cycle().skip((self.at & MASK) as usize);
                to.iter_mut().zip(from).for_each(|(t, v)| *t = *v);
            }
            self.at += need;
            return self.shut(out);
        }
        let mut frame = [0.0; super::block::MOST_CHANNELS];
        for i in 0..at.frames {
            let frame = &mut frame[..count];
            frame.fill(0.0);
            let place = &mut self.at;
            self.stream.add_frame(frame, |c| {
                let v = feed.channels.get(c);
                let v = v.map_or(0.0, |v| v[(*place & MASK) as usize]);
                if c + 1 == count {
                    *place += 1;
                }
                v
            });
            for (to, v) in out.channels_mut().zip(frame) {
                to[i] = *v;
            }
        }
        self.shut(out);
    }
    fn shut(&self, out: &mut Block) {
        if !self.gate.open.get() {
            out.be_silent(out.count());
        }
    }
}
