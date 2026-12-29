//! How a sound reaches the two ears of a head.
//!
//! Measured heads are tables that belong to those who measured them. This one
//! is worked out: a ball with an ear on each side, which a sound reaches at
//! different times and which takes high tones away on the side behind it, and
//! ears that send a little of a sound back, later or sooner by how high it
//! comes from.

use super::block::Block;
use super::graph::At;
use std::f64::consts::{FRAC_PI_2, PI};

/// How long sound takes for half the width of the head, in seconds.
const HALF: f64 = 0.0875 / 343.0;
/// What an ear sends back: how much, and how much later in seconds at least,
/// how much that changes with the height, and how fast.
const ECHOES: [(f32, f64, f64, f64); 5] = [
    (0.5, 2.0, 1.0, 1.0),
    (-1.0, 4.0, 5.0, 0.5),
    (0.5, 7.0, 5.0, 0.5),
    (-0.25, 11.0, 5.0, 0.5),
    (0.25, 13.0, 5.0, 0.5),
];
/// Those times are in frames of this rate.
const ECHO_RATE: f64 = 44_100.0;
/// Nothing is heard later than so many seconds after it came.
const LONGEST: f64 = 0.0015;

/// Where a sound comes from, as a way of length one: how far to the right, how
/// far up and how far to the front.
#[derive(Clone, Copy)]
pub struct Way {
    pub right: f64,
    pub up: f64,
    pub front: f64,
}
/// What one ear hears.
#[derive(Clone, Copy, Default)]
struct Ear {
    /// How many frames late the sound is, and then each echo.
    late: [f32; 6],
    /// How much of the high tones is left.
    high: f32,
    gain: f32,
}
pub struct Head {
    /// What came in last, for each ear.
    past: [Vec<f32>; 2],
    at: usize,
    /// So many frames more something may be heard.
    left: usize,
    ears: Option<[Ear; 2]>,
    /// What the shade of the head keeps from one sample to the next.
    last: [[f32; 2]; 2],
}
impl Head {
    pub fn new(at: &At) -> Head {
        let size = longest(at) + at.frames + 2;
        let past = || vec![0.0; size.next_power_of_two()];
        Head {
            past: [past(), past()],
            at: 0,
            left: 0,
            ears: None,
            last: [[0.0; 2]; 2],
        }
    }
    pub fn rings(&self) -> bool {
        self.left > 0
    }
    pub fn weigh(&self) -> usize {
        self.past[0].len() * 8
    }
    pub fn render(&mut self, at: &At, way: Way, gain: f64, from: &Block, out: &mut Block) {
        if from.active && !from.silent {
            self.left = longest(at) + at.frames;
        } else if self.left == 0 {
            return match from.active {
                true => out.be_silent(2),
                false => out.rest(),
            };
        }
        let mask = self.past[0].len() - 1;
        let next = [-1.0, 1.0].map(|side| ear(way, side, gain, at.rate));
        let now = self.ears.replace(next).unwrap_or(next);
        // The high tones that go round the head, as a filter for this rate.
        let (edge, twice) = (2.0 / HALF, 2.0 * at.rate);
        let of = |high: f32| (high * twice as f32) / (edge + twice) as f32;
        let low = (edge / (edge + twice)) as f32;
        let back = ((edge - twice) / (edge + twice)) as f32;
        let by = 1.0 / at.frames as f32;
        out.begin(2);
        for (e, to) in out.channels_mut().enumerate() {
            let from = match from.silent {
                true => &[][..],
                false => from.channel(e.min(from.count() - 1)),
            };
            let past = &mut self.past[e][..];
            for i in 0..at.frames {
                past[(self.at + i) & mask] = from.get(i).copied().unwrap_or(0.0);
            }
            let (now, next) = (now[e], next[e]);
            let [mut came, mut went] = self.last[e];
            for (i, to) in to.iter_mut().enumerate() {
                // From where it was to where it is, so that nothing clicks.
                let t = (i + 1) as f32 * by;
                let mix = |a: f32, b: f32| a + (b - a) * t;
                let read = |k: usize| {
                    let late = mix(now.late[k], next.late[k]);
                    let whole = late as usize;
                    let part = late - whole as f32;
                    let place = self.at + i + past.len() - whole;
                    let (a, b) = (past[place & mask], past[(place - 1) & mask]);
                    a + (b - a) * part
                };
                let mut x = read(0);
                for (k, echo) in ECHOES.iter().enumerate() {
                    x += read(k + 1) * echo.0;
                }
                let high = of(mix(now.high, next.high));
                let y = x * (low + high) + came * (low - high) - went * back;
                (came, went) = (x, y);
                *to = y * mix(now.gain, next.gain);
            }
            self.last[e] = [came, went];
        }
        self.at = (self.at + at.frames) & mask;
        self.left = self.left.saturating_sub(at.frames);
        if self.left == 0 {
            // What is left of it nobody can hear.
            self.last = [[0.0; 2]; 2];
        }
    }
}
fn longest(at: &At) -> usize {
    (LONGEST * at.rate) as usize + 2
}
/// What the ear on one side hears, -1 for the left one.
fn ear(way: Way, side: f64, gain: f64, rate: f64) -> Ear {
    let to = (way.right * side).clamp(-1.0, 1.0);
    let angle = to.acos();
    let late = match angle < FRAC_PI_2 {
        true => 1.0 - to,
        // It goes round the ball.
        false => 1.0 + angle - FRAC_PI_2,
    };
    let late = late * HALF * rate;
    // From below the front over the top to below the back.
    let height = FRAC_PI_2 - way.up.atan2(way.front);
    let flat = (1.0 - way.right * way.right).max(0.0).sqrt();
    let half = ((1.0 + flat) / 2.0).sqrt();
    let mut all = [late as f32; 6];
    for (l, (_, least, more, speed)) in all[1..].iter_mut().zip(ECHOES) {
        let echo = least + more * half * (speed * height).sin();
        *l = (late + echo.max(0.0) * rate / ECHO_RATE) as f32;
    }
    // The least is heard a little before the far end of the ball.
    let high = 1.05 + 0.95 * (angle / (PI * 5.0 / 6.0) * PI).cos();
    Ear {
        late: all,
        high: high as f32,
        gain: gain as f32,
    }
}
