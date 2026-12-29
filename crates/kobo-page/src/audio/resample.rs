//! The same sound at another rate.

use super::source::Sound;
use super::wave::between;
use std::f64::consts::PI;
use std::rc::Rc;

/// So many samples on each side are looked at for a new one.
const REACH: usize = 16;
/// So many places between two samples have factors of their own.
const PLACES: usize = 256;

/// How many frames a sound has at another rate.
pub fn frames(sound: &Sound, rate: f64) -> f64 {
    (sound.len() as f64 * rate / sound.rate).ceil()
}
/// The caller has made sure that there is room for that many.
pub fn whole(sound: Sound, rate: f64) -> Sound {
    if sound.rate == rate {
        return sound;
    }
    let step = sound.rate / rate;
    // Where the new rate is lower, what is too high for it has to go first, and
    // more samples count for each new one.
    let cut = (1.0 / step).min(1.0);
    let reach = (REACH as f64 / cut).ceil().min(4096.0) as usize;
    let factor = |x: f64| {
        let place = x / reach as f64;
        if place.abs() >= 1.0 {
            return 0.0;
        }
        let window = 0.42 + 0.5 * (PI * place).cos() + 0.08 * (2.0 * PI * place).cos();
        let y = PI * x * cut;
        let sinc = if y.abs() < 1e-9 { 1.0 } else { y.sin() / y };
        (sinc * window * cut) as f32
    };
    let row = |p: usize| {
        let part = p as f64 / PLACES as f64;
        (0..reach * 2).map(move |i| factor(i as f64 - (reach - 1) as f64 - part))
    };
    let table: Vec<f32> = (0..=PLACES).flat_map(row).collect();
    let count = frames(&sound, rate) as usize;
    let one = |from: &Rc<[f32]>| -> Rc<[f32]> {
        // Silence before and after it.
        let mut wide = vec![0.0; reach];
        wide.extend_from_slice(from);
        wide.resize(from.len() + reach * 3, 0.0);
        let at = |k: usize| {
            let x = k as f64 * step;
            let i = x as usize;
            let place = (x - i as f64) * PLACES as f64;
            let p = place as usize;
            let part = (place - p as f64) as f32;
            let near = wide.get(i + 1..i + 1 + reach * 2).unwrap_or(&[]);
            let rows = table.get(p * reach * 2..(p + 2) * reach * 2);
            let (a, b) = rows
                .unwrap_or(&[])
                .split_at(rows.map_or(0, |r| r.len() / 2));
            let all = near.iter().zip(a.iter().zip(b));
            all.map(|(v, (a, b))| v * (a + (b - a) * part)).sum()
        };
        (0..count).map(at).collect()
    };
    Sound {
        rate,
        channels: sound.channels.iter().map(one).collect(),
    }
}

/// Changes the rate of a sound while it is being made.
pub struct Stream {
    /// How far one sample out goes in what comes in.
    step: f64,
    /// Where between the second and the third of the last ones it is.
    at: f64,
    last: Vec<[f32; 4]>,
}
impl Stream {
    pub fn new(from: f64, to: f64, channels: usize) -> Stream {
        Stream {
            step: from / to,
            at: 1.0,
            last: vec![[0.0; 4]; channels],
        }
    }
    /// Adds the next frame to `out`, one sample for each channel. `next` gives
    /// the next sample of a channel, and is asked for all of them in turn.
    pub fn add_frame(&mut self, out: &mut [f32], mut next: impl FnMut(usize) -> f32) {
        while self.at >= 1.0 {
            self.at -= 1.0;
            for (i, l) in self.last.iter_mut().enumerate() {
                *l = [l[1], l[2], l[3], next(i)];
            }
        }
        let t = self.at as f32;
        for (o, l) in out.iter_mut().zip(&self.last) {
            *o += between(*l, t);
        }
        self.at += self.step;
    }
}
