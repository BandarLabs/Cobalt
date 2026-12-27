//! Which way up a photo is.

fn be16(b: &[u8], i: usize) -> Option<usize> {
    Some((usize::from(*b.get(i)?) << 8) | usize::from(*b.get(i + 1)?))
}

pub const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

/// The same as [`of`] for this kind of file, and `None` while its beginning has
/// not come. Notes that stand behind the pixels are not looked for: the page
/// has given the picture its place by then.
pub fn of_png(file: &[u8]) -> Option<u8> {
    let mut at = PNG.len();
    loop {
        let head = file.get(at..at.checked_add(8)?)?;
        let (long, kind) = head.split_at(4);
        let long = u32::from_be_bytes(long.try_into().ok()?) as usize;
        if kind == b"eXIf" {
            let notes = file.get(at + 8..(at + 8).checked_add(long)?)?;
            return Some(told(notes).unwrap_or(1));
        }
        if matches!(kind, b"IDAT" | b"IEND") || !kind.iter().all(u8::is_ascii_alphabetic) {
            return Some(1);
        }
        at = at.checked_add(12)?.checked_add(long)?;
    }
}
/// One to eight, as cameras count it. They store a photo as the sensor saw it
/// and tell how they were held.
pub fn of(file: &[u8]) -> u8 {
    if file.starts_with(PNG) {
        return of_png(file).unwrap_or(1);
    }
    let mut at = 2;
    while let Some(&[0xFF, kind]) = file.get(at..at + 2) {
        match kind {
            0xFF => at += 1,
            0x01 | 0xD0..=0xD8 => at += 2,
            0xDA | 0xD9 | 0xC0..=0xC3 => break,
            _ => {
                let Some(n) = be16(file, at + 2).filter(|n| *n >= 2) else {
                    break;
                };
                let own = file.get(at + 4..at + 2 + n).unwrap_or_default();
                if let Some(notes) = own.strip_prefix(b"Exif\0\0").filter(|_| kind == 0xE1) {
                    return told(notes).unwrap_or(1);
                }
                at += 2 + n;
            }
        }
    }
    1
}
/// The same from the notes of a camera.
fn told(notes: &[u8]) -> Option<u8> {
    let little = notes.starts_with(b"II");
    let two = |i: usize| {
        let b = [*notes.get(i)?, *notes.get(i.checked_add(1)?)?];
        Some(match little {
            true => u16::from_le_bytes(b),
            false => u16::from_be_bytes(b),
        } as usize)
    };
    let four = |i: usize| {
        let (a, b) = (two(i)?, two(i + 2)?);
        Some(if little { a | (b << 16) } else { (a << 16) | b })
    };
    let first = four(4).filter(|f| *f < notes.len())?;
    for k in 0..two(first)? {
        let at = first.checked_add(2 + k * 12)?;
        if two(at)? == 0x112 {
            return u8::try_from(two(at + 8)?)
                .ok()
                .filter(|n| (1..=8).contains(n));
        }
    }
    None
}
