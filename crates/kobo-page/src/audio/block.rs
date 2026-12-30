//! One block of sound: some channels of as many samples each, and how sound
//! with one number of channels becomes sound with another.

/// More channels than this no node takes.
pub const MOST_CHANNELS: usize = 32;

/// How the channels of an input are made to fit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fit {
    /// Two channels are left and right, six are those around a listener.
    Speakers,
    /// They mean nothing to each other: what is too much is left out, and what
    /// is missing is silent.
    Discrete,
}

/// Its memory stays from one block to the next, so that none is asked for while
/// sound is made.
#[derive(Default, Debug)]
pub struct Block {
    frames: usize,
    count: usize,
    /// All samples are zero, which saves whoever reads it from looking.
    pub silent: bool,
    /// Something makes this sound, though it may be silent. What is not made by
    /// anything has one channel, and none for a script that looks.
    pub active: bool,
    data: Vec<f32>,
    /// So many channels are known to hold zeros, which need not be written
    /// again in every block that nothing is heard in.
    zeros: usize,
}
impl Block {
    pub fn new(frames: usize) -> Block {
        Block {
            frames,
            count: 1,
            silent: true,
            active: false,
            data: vec![0.0; frames],
            zeros: 1,
        }
    }
    pub fn count(&self) -> usize {
        self.count
    }
    pub fn frames(&self) -> usize {
        self.frames
    }
    pub fn weigh(&self) -> usize {
        self.data.capacity() * 4
    }
    /// Gives it so many channels. What was in them is undefined until they are
    /// written.
    pub fn set_count(&mut self, count: usize) {
        self.count = count.clamp(1, MOST_CHANNELS);
        let need = self.count * self.frames;
        if self.data.len() < need {
            self.data.resize(need, 0.0);
        }
    }
    /// The one silent channel of what nothing makes.
    pub fn rest(&mut self) {
        self.set_count(1);
        self.zero();
        self.active = false;
    }
    /// Silence in so many channels, made by something.
    pub fn be_silent(&mut self, count: usize) {
        self.set_count(count);
        self.zero();
        self.active = true;
    }
    fn zero(&mut self) {
        if self.zeros < self.count {
            let end = self.count * self.frames;
            self.data[..end].fill(0.0);
            self.zeros = self.count;
        }
        self.silent = true;
    }
    /// Begins to be written by something, with zeros in all channels.
    pub fn begin(&mut self, count: usize) {
        self.be_silent(count);
        (self.silent, self.zeros) = (false, 0);
    }
    /// The same for whoever writes every sample.
    pub fn open(&mut self, count: usize) {
        self.set_count(count);
        (self.silent, self.active, self.zeros) = (false, true, 0);
    }
    /// A channel; nothing for one that it does not have.
    pub fn channel(&self, i: usize) -> &[f32] {
        let from = i.min(self.count) * self.frames;
        let end = (from + self.frames).min(self.count * self.frames);
        &self.data[from..end]
    }
    pub fn channel_mut(&mut self, i: usize) -> &mut [f32] {
        let from = i.min(self.count) * self.frames;
        let end = (from + self.frames).min(self.count * self.frames);
        self.zeros = 0;
        &mut self.data[from..end]
    }
    pub fn channels(&self) -> impl Iterator<Item = &[f32]> {
        self.data[..self.count * self.frames].chunks_exact(self.frames)
    }
    pub fn channels_mut(&mut self) -> impl Iterator<Item = &mut [f32]> {
        self.zeros = 0;
        self.data[..self.count * self.frames].chunks_exact_mut(self.frames)
    }
    /// The first two channels, for whoever makes both at once.
    pub fn pair_mut(&mut self) -> (&mut [f32], &mut [f32]) {
        self.set_count(self.count.max(2));
        self.zeros = 0;
        let (a, b) = self.data.split_at_mut(self.frames);
        (a, &mut b[..self.frames])
    }
    pub fn copy_from(&mut self, from: &Block) {
        if from.silent {
            self.be_silent(from.count);
        } else {
            self.open(from.count);
            for (to, from) in self.channels_mut().zip(from.channels()) {
                to.copy_from_slice(from);
            }
        }
        self.active = from.active;
    }

    /// Adds other sound to what is here, in the channels that this one has.
    pub fn add(&mut self, from: &Block, fit: Fit) {
        self.active |= from.active;
        if from.silent {
            return;
        }
        let was_silent = std::mem::replace(&mut self.silent, false);
        self.zeros = 0;
        let (n, m) = (from.count, self.count);
        if n == m && was_silent {
            for (to, from) in self.channels_mut().zip(from.channels()) {
                to.copy_from_slice(from);
            }
            return;
        }
        let ways: &[(usize, usize, f32)] = match (fit, n, m) {
            (Fit::Speakers, 1, 2 | 4) => &[(0, 0, 1.0), (0, 1, 1.0)],
            (Fit::Speakers, 1, 6) => &[(0, 2, 1.0)],
            (Fit::Speakers, 2, 1) => &[(0, 0, 0.5), (1, 0, 0.5)],
            (Fit::Speakers, 4, 1) => &[(0, 0, 0.25), (1, 0, 0.25), (2, 0, 0.25), (3, 0, 0.25)],
            (Fit::Speakers, 6, 1) => &[
                (0, 0, HALF),
                (1, 0, HALF),
                (2, 0, 1.0),
                (4, 0, 0.5),
                (5, 0, 0.5),
            ],
            (Fit::Speakers, 4, 2) => &[(0, 0, 0.5), (2, 0, 0.5), (1, 1, 0.5), (3, 1, 0.5)],
            (Fit::Speakers, 6, 2) => &[
                (0, 0, 1.0),
                (2, 0, HALF),
                (4, 0, HALF),
                (1, 1, 1.0),
                (2, 1, HALF),
                (5, 1, HALF),
            ],
            (Fit::Speakers, 4, 6) => &[(0, 0, 1.0), (1, 1, 1.0), (2, 4, 1.0), (3, 5, 1.0)],
            (Fit::Speakers, 6, 4) => &[
                (0, 0, 1.0),
                (2, 0, HALF),
                (1, 1, 1.0),
                (2, 1, HALF),
                (4, 2, 1.0),
                (5, 3, 1.0),
            ],
            _ => {
                for (to, from) in self.channels_mut().zip(from.channels()) {
                    add(to, from, 1.0);
                }
                return;
            }
        };
        for &(f, t, by) in ways {
            add(self.channel_mut(t), from.channel(f), by);
        }
    }
}
/// The root of a half: two speakers with this much of a sound are as loud as
/// one that has all of it.
const HALF: f32 = std::f32::consts::FRAC_1_SQRT_2;

fn add(to: &mut [f32], from: &[f32], by: f32) {
    if by == 1.0 {
        to.iter_mut().zip(from).for_each(|(t, f)| *t += f);
    } else {
        to.iter_mut().zip(from).for_each(|(t, f)| *t += f * by);
    }
}
