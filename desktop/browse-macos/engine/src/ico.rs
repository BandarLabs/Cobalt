//! Reads `.ico` files, in which many sites still keep the picture for their
//! tab: several sizes of it in one file, each a PNG or an old bitmap.

/// What the best picture in such a file is.
#[derive(Debug, PartialEq)]
pub enum Best<'a> {
    /// A file of its own.
    Png(&'a [u8]),
    /// Width, height, and four bytes to a dot.
    Dots(u32, u32, Vec<u8>),
}

fn two(b: &[u8], at: usize) -> Option<usize> {
    let b = b.get(at..at + 2)?;
    Some(u16::from_le_bytes([b[0], b[1]]).into())
}
fn four(b: &[u8], at: usize) -> Option<usize> {
    let b = b.get(at..at + 4)?;
    usize::try_from(u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok()
}

/// The one that is nearest to `side` dots and not smaller, if there is one.
pub fn best(file: &[u8], side: usize) -> Option<Best<'_>> {
    if two(file, 0)? != 0 || two(file, 2)? != 1 {
        return None;
    }
    let count = two(file, 4)?.min(64);
    let mut all: Vec<(usize, usize, &[u8])> = (0..count)
        .filter_map(|n| {
            let at = 6 + n * 16;
            // A side of 256 does not fit into its byte and is written as 0.
            let wide = match *file.get(at)? {
                0 => 256,
                w => usize::from(w),
            };
            let from = four(file, at + 12)?;
            let part = file.get(from..from.checked_add(four(file, at + 8)?)?)?;
            Some((wide, two(file, at + 6)?, part))
        })
        .collect();
    let far = |w: usize| if w >= side { w - side } else { 1000 + side - w };
    all.sort_by_key(|(w, deep, _)| (far(*w), usize::MAX - deep));
    all.into_iter().find_map(|(_, _, part)| {
        if part.starts_with(b"\x89PNG") {
            return Some(Best::Png(part));
        }
        bitmap(part)
    })
}

/// A bitmap without the header that files of that kind have. Beneath it lies a
/// second one with a bit for every dot that is not seen.
fn bitmap(b: &[u8]) -> Option<Best<'static>> {
    let head = four(b, 0)?;
    let (w, twice) = (four(b, 4)?, four(b, 8)?);
    let (deep, packed, given) = (two(b, 14)?, four(b, 16)?, four(b, 32)?);
    let h = twice / 2;
    if !(40..=124).contains(&head) || packed != 0 || w == 0 || h == 0 || w > 256 || h > 256 {
        return None;
    }
    let colors = match deep {
        1 | 4 | 8 if given == 0 => 1 << deep,
        1 | 4 | 8 => given.min(1 << deep),
        24 | 32 => 0,
        _ => return None,
    };
    let table = b.get(head..head + colors * 4)?;
    let row = |bits: usize| (w * bits).div_ceil(32) * 4;
    let start = head + colors * 4;
    let dots = b.get(start..start + row(deep) * h)?;
    let hidden = b.get(start + row(deep) * h..).unwrap_or(&[]);
    let mut out = Vec::with_capacity(w * h * 4);
    // The rows stand upside down.
    for y in (0..h).rev() {
        let line = &dots[y * row(deep)..][..row(deep)];
        for x in 0..w {
            let bgr = match deep {
                24 | 32 => &line[x * deep / 8..][..deep / 8],
                _ => {
                    let bits = usize::from(line[x * deep / 8]) >> (8 - deep - x * deep % 8);
                    let color = bits & ((1 << deep) - 1);
                    table.get(color * 4..color * 4 + 3)?
                }
            };
            let is_hidden = hidden
                .get(y * row(1) + x / 8)
                .is_some_and(|b| (b >> (7 - x % 8)) & 1 == 1);
            let clear = match deep {
                32 => bgr[3],
                _ if is_hidden => 0,
                _ => 255,
            };
            out.extend([bgr[2], bgr[1], bgr[0], clear]);
        }
    }
    // Some have 32 bits and say nothing in the last eight.
    if deep == 32 && out.chunks_exact(4).all(|d| d[3] == 0) {
        for d in out.chunks_exact_mut(4) {
            d[3] = 255;
        }
    }
    Some(Best::Dots(w as u32, h as u32, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(parts: &[(u8, u16, Vec<u8>)]) -> Vec<u8> {
        let mut out = vec![0, 0, 1, 0, parts.len() as u8, 0];
        let mut at = 6 + parts.len() * 16;
        for (side, deep, part) in parts {
            out.extend([*side, *side, 0, 0, 1, 0]);
            out.extend(deep.to_le_bytes());
            out.extend((part.len() as u32).to_le_bytes());
            out.extend((at as u32).to_le_bytes());
            at += part.len();
        }
        parts.iter().for_each(|p| out.extend(&p.2));
        out
    }
    fn header(w: u32, h: u32, deep: u16) -> Vec<u8> {
        let mut b = vec![0; 40];
        b[0] = 40;
        b[4..8].copy_from_slice(&w.to_le_bytes());
        b[8..12].copy_from_slice(&(h * 2).to_le_bytes());
        b[14..16].copy_from_slice(&deep.to_le_bytes());
        b
    }
    #[test]
    fn the_size_that_will_do_is_taken_and_its_rows_are_turned() {
        let mut small = header(1, 2, 32);
        small.extend([1, 2, 3, 255, 4, 5, 6, 128]);
        let png = b"\x89PNG and more".to_vec();
        let f = file(&[(1, 32, small.clone()), (32, 32, png.clone())]);
        assert_eq!(best(&f, 32), Some(Best::Png(&png)));
        assert_eq!(
            best(&file(&[(1, 32, small)]), 32),
            Some(Best::Dots(1, 2, vec![6, 5, 4, 128, 3, 2, 1, 255]))
        );
    }
    #[test]
    fn few_colors_come_from_a_table_and_the_second_bitmap_hides_dots() {
        let mut b = header(2, 1, 1);
        b.extend([0, 0, 0, 0, 10, 20, 30, 0]);
        // One dot of the second color and one of the first, which is hidden.
        b.extend([0b1000_0000, 0, 0, 0, 0b0100_0000, 0, 0, 0]);
        let f = file(&[(2, 1, b)]);
        let want = Best::Dots(2, 1, vec![30, 20, 10, 255, 0, 0, 0, 0]);
        assert_eq!(best(&f, 32), Some(want));
    }
    #[test]
    fn a_file_that_lies_about_itself_is_none() {
        let mut b = header(200, 200, 32);
        b.extend([0; 16]);
        let f = file(&[(200, 32, b)]);
        assert_eq!(best(&f, 32), None);
        for end in 0..f.len() {
            best(&f[..end], 32);
        }
        assert_eq!(best(b"<html>", 32), None);
    }
}
