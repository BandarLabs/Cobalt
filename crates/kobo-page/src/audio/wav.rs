//! Reads sound that is kept in a file sample by sample.

use super::block::MOST_CHANNELS;
use super::source::Sound;

const WHOLE: u16 = 1;
const FLOAT: u16 = 3;
/// The kind is said further on.
const EXTENDED: u16 = 0xfffe;

struct Format {
    kind: u16,
    channels: usize,
    rate: u32,
    /// The bytes of one sample.
    wide: usize,
}
fn number<const N: usize>(b: &[u8], at: usize) -> Option<[u8; N]> {
    b.get(at..at.checked_add(N)?)?.try_into().ok()
}
fn short(b: &[u8], at: usize) -> Option<u16> {
    number(b, at).map(u16::from_le_bytes)
}
fn format(b: &[u8]) -> Option<Format> {
    let mut kind = short(b, 0)?;
    if kind == EXTENDED {
        kind = short(b, 24)?;
    }
    let bits = short(b, 14)?;
    let f = Format {
        kind,
        channels: short(b, 2)?.into(),
        rate: number(b, 4).map(u32::from_le_bytes)?,
        wide: usize::from(bits).div_ceil(8),
    };
    let known = match kind {
        WHOLE => matches!(f.wide, 1..=4),
        FLOAT => matches!(f.wide, 4 | 8),
        _ => false,
    };
    (known && (1..=MOST_CHANNELS).contains(&f.channels) && f.rate > 0).then_some(f)
}
/// `None` for anything that is not such a file. One that ends early has what
/// is there.
pub fn read(b: &[u8]) -> Option<Sound> {
    if b.get(..4)? != b"RIFF" || b.get(8..12)? != b"WAVE" {
        return None;
    }
    let mut at = 12_usize;
    let mut found = None;
    loop {
        let name = b.get(at..at.checked_add(4)?)?;
        let long = number(b, at + 4).map(u32::from_le_bytes)? as usize;
        let from = at + 8;
        let end = from.saturating_add(long).min(b.len());
        let part = b.get(from..end)?;
        match (name, &found) {
            (b"fmt ", _) => found = Some(format(part)?),
            (b"data", Some(f)) => return Some(samples(f, part)),
            _ => {}
        }
        // A part of an odd length has a byte behind it that counts for nothing.
        at = from.checked_add(long)?.checked_add(long & 1)?;
    }
}
fn samples(f: &Format, b: &[u8]) -> Sound {
    let frame = f.wide * f.channels;
    let of = |s: &[u8]| -> f32 {
        // The bytes of a whole number, put at the upper end of a larger one.
        let whole = |s: &[u8]| {
            let mut all = [0; 4];
            all[4 - s.len()..].copy_from_slice(s);
            i32::from_le_bytes(all) as f32 / 2_147_483_648.0
        };
        match (f.kind, s) {
            (WHOLE, [v]) => (f32::from(*v) - 128.0) / 128.0,
            (FLOAT, &[a, b, c, d]) => f32::from_le_bytes([a, b, c, d]),
            (FLOAT, &[a, b, c, d, e, f, g, h]) => {
                f64::from_le_bytes([a, b, c, d, e, f, g, h]) as f32
            }
            (WHOLE, s) if s.len() <= 4 => whole(s),
            _ => 0.0,
        }
    };
    let channel = |i: usize| {
        let all = b.chunks_exact(frame);
        all.map(|c| of(&c[i * f.wide..(i + 1) * f.wide])).collect()
    };
    Sound {
        rate: f.rate.into(),
        channels: (0..f.channels).map(channel).collect(),
    }
}
