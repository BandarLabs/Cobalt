//! Small bounded polyphonic synth. Keep voice state across audio buffers.
//! The sequencer uses MIDI channel ten. Its note-offs bound MIDI events,
//! while percussion sounds have their own decay tails.
use std::f64::consts::TAU;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Instrument {
    Piano,
    Organ,
    Bass,
    Bell,
    Drums,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kit {
    Standard,
    Electronic,
    EightOhEight,
}

const RATE: f64 = 48_000.0;
const LIMIT: usize = 16;
pub(super) const BLOCK_BYTES: usize = 960; // 10 ms, mono signed 16-bit PCM.

pub(super) struct Synth {
    instrument: Instrument,
    kit: Kit,
    voices: Vec<Voice>,
}

struct Voice {
    channel: u8,
    note: u8,
    drum: Option<u8>,
    gain: f64,
    frequency: f64,
    time: f64,
    release: Option<f64>,
    noise: u32,
}

impl Synth {
    pub(super) fn new(instrument: Instrument, kit: Kit) -> Self {
        Self {
            instrument,
            kit,
            voices: Vec::with_capacity(LIMIT),
        }
    }

    pub(super) fn event(&mut self, [status, key, velocity]: [u8; 3]) {
        let channel = status & 15;
        if !matches!(channel, 0 | 9) || key > 127 || velocity > 127 {
            return;
        }
        let same = |v: &Voice| v.channel == channel && v.note == key;
        match (status & 0xf0, key, velocity) {
            (0xb0, 120 | 123, _) => self.voices.clear(),
            (0x80, _, _) | (0x90, _, 0) => {
                for v in &mut self.voices {
                    if same(v) && v.drum.is_none() && v.release.is_none() {
                        // A down and up may arrive together after a very quick tap.
                        v.release = Some(v.time.max(0.075));
                    }
                }
            }
            (0x90, _, _) => {
                let drum = if channel == 9 {
                    Some(key)
                } else if self.instrument == Instrument::Drums {
                    // Same white-key layout as the Mac app, from C.
                    let pads = [36, 37, 38, 39, 42, 46, 49, 45, 51, 47, 56, 50];
                    Some(pads[usize::from(key % 12)])
                } else {
                    None
                };
                self.voices
                    .retain(|v| !(same(v) || drum == Some(42) && v.drum == Some(46)));
                if self.voices.len() == LIMIT {
                    self.voices.remove(0);
                }
                self.voices.push(Voice {
                    channel,
                    note: key,
                    drum,
                    gain: f64::from(velocity) / 127.0,
                    frequency: 440.0 * ((f64::from(drum.unwrap_or(key)) - 69.0) / 12.0).exp2(),
                    time: 0.0,
                    release: None,
                    noise: u32::from(drum.unwrap_or(key)) + 1,
                });
            }
            _ => {}
        }
    }

    #[allow(clippy::cast_possible_truncation)] // tanh bounds the mixed signal to [-1, 1].
    pub(super) fn render(&mut self, block: &mut [u8; BLOCK_BYTES]) {
        if self.voices.is_empty() {
            block.fill(0);
            return;
        }
        for bytes in block.chunks_exact_mut(2) {
            let mut mix = 0.0;
            for v in &mut self.voices {
                mix += v.sample(self.instrument, self.kit) * v.gain;
            }
            let value = ((mix * 0.36).tanh() * 26_000.0) as i16;
            bytes.copy_from_slice(&value.to_le_bytes());
        }
        self.voices.retain(|v| {
            v.time < if v.drum.is_some() { 1.8 } else { 60.0 }
                && v.release.is_none_or(|at| v.time < at + 0.2)
        });
    }
}

impl Voice {
    fn sample(&mut self, instrument: Instrument, kit: Kit) -> f64 {
        let t = self.time;
        self.time += 1.0 / RATE;
        if let Some(key) = self.drum {
            return self.percussion(t, key, kit);
        }
        let phase = TAU * self.frequency * t;
        let sample = match instrument {
            Instrument::Piano => {
                (phase.sin()
                    + 0.4 * (2.01 * phase).sin() * (-6.0 * t).exp()
                    + 0.2 * (3.0 * phase).sin())
                    * (-1.45 * t).exp()
            }
            Instrument::Organ => {
                phase.sin() + 0.35 * (2.0 * phase).sin() + 0.24 * (4.0 * phase).sin()
            }
            Instrument::Bass => (0.5 * phase).sin() + 0.24 * phase.sin(),
            Instrument::Bell => {
                (phase.sin() + 0.5 * (2.74 * phase).sin() + 0.3 * (5.4 * phase).sin())
                    * (-2.0 * t).exp()
            }
            Instrument::Drums => 0.0,
        };
        let release = self
            .release
            .map_or(1.0, |at| (-36.0 * (t - at).max(0.0)).exp());
        sample * (t * 300.0).min(1.0) * release
    }

    fn percussion(&mut self, t: f64, key: u8, kit: Kit) -> f64 {
        self.noise ^= self.noise << 13;
        self.noise ^= self.noise >> 17;
        self.noise ^= self.noise << 5;
        let noise = f64::from(self.noise.to_le_bytes()[0]) / 127.5 - 1.0;
        let (pitch, decay, tone) = match kit {
            Kit::Standard => (66.0, 10.0, noise),
            Kit::Electronic => (58.0, 7.0, (TAU * 7241.0 * t).sin() * 0.55 + noise * 0.5),
            Kit::EightOhEight => (47.0, 4.0, (TAU * 5501.0 * t).sin() * 0.4 + noise * 0.7),
        };
        match key {
            35 | 36 => {
                (TAU * (pitch * t + 2.8 * (1.0 - (-45.0 * t).exp()))).sin() * (-decay * t).exp()
            }
            37..=40 => (noise + 0.7 * (TAU * (pitch + 130.0) * t).sin()) * (-16.0 * t).exp(),
            42 | 44 => tone * (-49.0 * t).exp(),
            46 | 49 | 51 => tone * (-6.0 * t).exp(),
            _ => (TAU * self.frequency * t).sin() * (-10.0 * t).exp(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_taps_sound_and_release_and_all_notes_off_clears_held_keys() {
        let mut out = [0; BLOCK_BYTES];
        let mut synth = Synth::new(Instrument::Organ, Kit::Standard);
        synth.event([0x90, 60, 90]);
        synth.event([0x90, 60, 0]);
        synth.render(&mut out);
        assert!(out.iter().any(|x| *x != 0));
        for _ in 0..32 {
            synth.render(&mut out);
        }
        assert_eq!(out, [0; BLOCK_BYTES]);
        for key in 0..=127 {
            synth.event([0x90, key, 90]);
        }
        assert_eq!(synth.voices.len(), LIMIT);
        synth.event([0xb0, 123, 0]);
        assert!(synth.voices.is_empty());
    }

    #[test]
    fn drum_keys_use_the_same_kit_and_pitches_as_the_sequencer() {
        let mut keys = Synth::new(Instrument::Drums, Kit::Electronic);
        let mut seq = Synth::new(Instrument::Piano, Kit::Electronic);
        keys.event([0x90, 48, 100]);
        seq.event([0x99, 36, 100]);
        let mut a = [0; BLOCK_BYTES];
        let mut b = [0; BLOCK_BYTES];
        keys.render(&mut a);
        seq.render(&mut b);
        assert_eq!(a, b);
    }

    #[test]
    fn kits_are_distinct_and_sequencer_drums_do_not_cut_off_with_the_keys() {
        let blocks = [Kit::Standard, Kit::Electronic, Kit::EightOhEight].map(|kit| {
            let mut s = Synth::new(Instrument::Piano, kit);
            s.event([0x99, 36, 120]);
            s.event([0x89, 36, 0]);
            let mut out = [0; BLOCK_BYTES];
            s.render(&mut out);
            assert!(out.iter().any(|x| *x != 0));
            out
        });
        assert_ne!(blocks[0], blocks[1]);
        assert_ne!(blocks[1], blocks[2]);
    }
}
