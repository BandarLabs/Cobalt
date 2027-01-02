//! Pictures that are not photos of a camera.

use super::shrink::Shrink;
use super::{Order, PIXELS};
use image_webp::{vp8::Vp8Decoder, WebPDecoder};
use std::io::Cursor;

/// How many pixels there are, if that is not too many.
fn pixels(size: [usize; 2]) -> Option<usize> {
    size[0].checked_mul(size[1]).filter(|n| *n <= PIXELS)
}
/// Whether so many bytes for each pixel are not too much.
fn fits(size: [usize; 2], bytes: usize, room: usize) -> Option<usize> {
    let all = pixels(size)?.checked_mul(bytes)?;
    (all <= room).then_some(all)
}

pub fn png(file: &[u8], order: Order) -> Option<Shrink> {
    let mut d = png::Decoder::new_with_limits(Cursor::new(file), png::Limits { bytes: order.room });
    d.set_transformations(png::Transformations::normalize_to_color8());
    let mut d = d.read_info().ok()?;
    let size = [d.info().width, d.info().height].map(|n| n as usize);
    pixels(size)?;
    let mut out = Shrink::new(size, order)?;
    let each = d.output_color_type().0.samples();
    let mut put = |row: &[u8]| match each {
        1 => out.row::<1>(row),
        2 => out.row::<2>(row),
        3 => out.row::<3>(row),
        _ => out.row::<4>(row),
    };
    if d.info().interlaced {
        // It gets finer all over with each part. Of a file that was cut off the
        // parts that came are shown, each of their pixels as large as the gap
        // that later ones would have filled.
        let wide = size[0] * each;
        let mut all = vec![0; fits(size, each, order.room)?];
        let mut rows = 0;
        while let Ok(Some(row)) = d.next_interlaced_row() {
            let png::InterlaceInfo::Adam7(at) = row.interlace() else {
                break;
            };
            png::splat_interlaced_row(&mut all, wide, row.data(), at, each as u8 * 8);
            rows += 1;
        }
        // A row of the first part stands for eight, and the ones after that
        // part find every row begun. What no row stands for stays clear.
        all.chunks_exact(wide).take(rows * 8).for_each(put);
    } else {
        while let Ok(Some(row)) = d.next_row() {
            put(row.data());
        }
    }
    Some(out)
}

pub fn gif(file: &[u8], order: Order) -> Option<Shrink> {
    let mut o = gif::DecodeOptions::new();
    o.set_color_output(gif::ColorOutput::Indexed);
    let most = std::num::NonZeroU64::new(order.room as u64)?;
    o.set_memory_limit(gif::MemoryLimit::Bytes(most));
    let mut d = o.read_info(Cursor::new(file)).ok()?;
    let size = [d.width(), d.height()].map(usize::from);
    fits(size, 1, order.room)?;
    let common = d.global_palette().map(<[u8]>::to_vec);
    let frame = d.read_next_frame().ok()??;
    let colors = frame.palette.clone().or(common)?;
    let [left, top, w, h] = [frame.left, frame.top, frame.width, frame.height].map(usize::from);
    let mut out = Shrink::new(size, order)?;
    let mut line = vec![0; size[0] * 4];
    for y in 0..size[1] {
        line.fill(0);
        let own = y
            .checked_sub(top)
            .filter(|y| *y < h)
            .and_then(|y| frame.buffer.get(y * w..(y + 1) * w));
        let to = line.chunks_exact_mut(4).skip(left);
        for (to, &i) in to.zip(own.unwrap_or_default()) {
            let at = usize::from(i) * 3;
            if let Some(c) = colors
                .get(at..at + 3)
                .filter(|_| frame.transparent != Some(i))
            {
                to.copy_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
        out.row::<4>(&line);
    }
    Some(out)
}

/// A part of such a file by its name.
fn part<'a>(file: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    let mut at = 12;
    loop {
        let head = file.get(at..at + 8)?;
        let size = u32::from_le_bytes(head[4..].try_into().ok()?) as usize;
        let body = &file[at + 8..];
        if head.starts_with(name) {
            // The rest may not have come.
            return Some(&body[..size.min(body.len())]);
        }
        at = at.checked_add(8 + size + size % 2)?;
    }
}
fn le16(b: &[u8], i: usize) -> Option<usize> {
    Some(usize::from(*b.get(i)?) | (usize::from(*b.get(i + 1)?) << 8))
}
pub fn webp(file: &[u8], order: Order) -> Option<Shrink> {
    if part(file, b"ANIM").is_some() {
        // The first picture of one that moves is put on a sheet of its own.
        let mut d = WebPDecoder::new(Cursor::new(file)).ok()?;
        let size = [d.dimensions().0, d.dimensions().1].map(|n| n as usize);
        fits(size, 10, order.room)?;
        d.set_memory_limit(order.room);
        let mut all = vec![0; d.output_buffer_size()?];
        d.read_image(&mut all).ok()?;
        let mut out = Shrink::new(size, order)?;
        match d.has_alpha() {
            true => all.chunks_exact(size[0] * 4).for_each(|r| out.row::<4>(r)),
            false => all.chunks_exact(size[0] * 3).for_each(|r| out.row::<3>(r)),
        }
        return Some(out);
    }
    if let Some(own) = part(file, b"VP8L") {
        let bits = le16(own, 1)? | (le16(own, 3)? << 16);
        let size = [(bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1];
        let is_clear = (bits >> 28) & 1 == 1;
        let mut all = exact(size, own.get(5..)?, order.room)?;
        if !is_clear {
            all.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        }
        let mut out = Shrink::new(size, order)?;
        all.chunks_exact(size[0] * 4).for_each(|r| out.row::<4>(r));
        return Some(out);
    }
    let own = part(file, b"VP8 ")?;
    let size = [le16(own, 6)? & 0x3FFF, le16(own, 8)? & 0x3FFF];
    let alpha = match part(file, b"ALPH") {
        Some(own) => Some(see_through(size, own, order.room)?),
        None => None,
    };
    // A brightness for each pixel and two colors for each four.
    fits(size, 2 + usize::from(alpha.is_some()), order.room)?;
    let frame = Vp8Decoder::decode_frame(own).ok()?;
    if [frame.width, frame.height].map(usize::from) != size {
        return None;
    }
    let wide = size[0].div_ceil(16) * 16;
    let mut out = Shrink::new(size, order)?;
    let mut line = Vec::with_capacity(size[0] * 4);
    for y in 0..size[1] {
        let bright = frame.ybuf.get(y * wide..y * wide + size[0])?;
        let at = y / 2 * (wide / 2);
        let half = size[0].div_ceil(2);
        let [b, r] = [&frame.ubuf, &frame.vbuf].map(|p| p.get(at..at + half));
        let (b, r) = b.zip(r)?;
        let clear = alpha.as_ref().map(|a| &a[y * size[0]..][..size[0]]);
        let of = |x: usize| clear.map_or(255, |a| a[x]);
        line.clear();
        if order.is_bright() {
            for (x, v) in bright.iter().enumerate() {
                line.extend([level(i32::from(*v) * 76309 - 16 * 76309), of(x)]);
            }
            out.row::<2>(&line);
            continue;
        }
        for (x, v) in bright.iter().enumerate() {
            // Each color stands in the middle of two pixels, and gives a
            // quarter to the one beside it.
            let i = x / 2;
            let beside = match x % 2 {
                0 => i.saturating_sub(1),
                _ => (i + 1).min(half - 1),
            };
            let mid = |p: &[u8]| (i32::from(p[i]) * 3 + i32::from(p[beside]) + 2) / 4 - 128;
            let (v, b, r) = ((i32::from(*v) - 16) * 76309, mid(b), mid(r));
            let c = [v + 104_597 * r, v - 25675 * b - 53279 * r, v + 132_201 * b].map(level);
            line.extend([c[0], c[1], c[2], of(x)]);
        }
        out.row::<4>(&line);
    }
    Some(out)
}
fn level(v: i32) -> u8 {
    ((v + 32768) >> 16).clamp(0, 255) as u8
}
/// The pixels of one that keeps every number, from what comes after its size.
fn exact(size: [usize; 2], own: &[u8], room: usize) -> Option<Vec<u8>> {
    let mut all = vec![0; fits(size, 4, room)?];
    // It is told to have an alpha, or twice the room would be taken.
    let bits = (size[0] - 1) as u32 | (((size[1] - 1) as u32) << 14) | (1 << 28);
    let mut file = Vec::with_capacity(own.len() + 26);
    file.extend(b"RIFF");
    file.extend((own.len() as u32 + 18 + own.len() as u32 % 2).to_le_bytes());
    file.extend(b"WEBPVP8L");
    file.extend((own.len() as u32 + 5).to_le_bytes());
    file.push(0x2F);
    file.extend(bits.to_le_bytes());
    file.extend(own);
    file.push(0);
    let mut d = WebPDecoder::new(Cursor::new(file)).ok()?;
    if d.output_buffer_size() != Some(all.len()) {
        return None;
    }
    d.read_image(&mut all).ok()?;
    Some(all)
}
/// How much each pixel of a photo hides, which is stored beside it.
fn see_through(size: [usize; 2], own: &[u8], room: usize) -> Option<Vec<u8>> {
    let (&how, own) = own.split_first()?;
    let all = pixels(size).filter(|n| *n > 0)?;
    let mut out = match how & 3 {
        0 => own.get(..all).filter(|_| all <= room)?.to_vec(),
        1 => exact(size, own, room)?
            .chunks_exact(4)
            .map(|p| p[1])
            .collect(),
        _ => return None,
    };
    // What is stored is how far each is off from those before it.
    let w = size[0];
    for i in 0..all {
        let left = (i % w > 0).then(|| out[i - 1]);
        let up = (i >= w).then(|| out[i - w]);
        let guess = match ((how >> 2) & 3, left, up) {
            (0, ..) | (_, None, None) => 0,
            (1, Some(l), _) | (_, Some(l), None) => l,
            (_, None, Some(u)) | (2, _, Some(u)) => u,
            (_, Some(l), Some(u)) => {
                let corner = i16::from(out[i - w - 1]);
                (i16::from(l) + i16::from(u) - corner).clamp(0, 255) as u8
            }
        };
        out[i] = out[i].wrapping_add(guess);
    }
    Some(out)
}

pub fn avif(file: &[u8], order: Order) -> Option<Shrink> {
    let own = kobo_avif::Avif::open(file).ok()?;
    let size = own.size.map(|n| n as usize);
    let mut out = Shrink::new(size, order)?;
    let order = kobo_avif::Order {
        greys: order.is_bright(),
        pixels: order.avif,
        // Two of its pixels in one hide what is left out then.
        rough: !order.paper && (0..2).all(|i| size[i] >= order.need[i] * 2),
    };
    let put = &mut |each: usize, row: &[u8]| match each {
        1 => out.row::<1>(row),
        2 => out.row::<2>(row),
        3 => out.row::<3>(row),
        _ => out.row::<4>(row),
    };
    // The rows that came before a fault are shown.
    let _ = own.rows(order, put);
    Some(out)
}

/// The icon of a site, and what else the oldest of pages have.
pub fn icon(file: &[u8], order: Order) -> Option<Shrink> {
    let mut reader = image::ImageReader::new(Cursor::new(file))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(order.room as u64);
    reader.limits(limits);
    let all = reader.decode().ok()?.into_rgba8();
    let size = [all.width(), all.height()].map(|n| n as usize);
    let mut out = Shrink::new(size, order)?;
    all.chunks_exact(size[0] * 4).for_each(|r| out.row::<4>(r));
    Some(out)
}

#[cfg(test)]
mod tests {
    use crate::files::decode;

    /// The red of the first pixel in each row, or nothing where it is clear.
    fn reds(file: &[u8]) -> Vec<Option<u8>> {
        let i = decode(file, [9, 9], false).expect("some of it came");
        assert_eq!(i.size, [9, 9]);
        let rows = i.rgba.chunks_exact(9 * 4);
        rows.map(|r| (r[3] > 0).then_some(r[0])).collect()
    }
    #[test]
    fn an_interlaced_png_that_was_cut_off_shows_the_parts_that_came() {
        // Nine pixels each way, stored and not pressed. Row y is a red of
        // 20y + 10, and its pixels begin after 48 bytes.
        let file = include_bytes!("samples/interlaced.png");
        let whole: Vec<_> = (0..9).map(|y| Some(y * 20 + 10)).collect();
        assert_eq!(reds(file), whole);

        // The first part has rows 0 and 8, of seven bytes each. They stand for
        // all the others, and one alone stands for no more than eight.
        let mut first = vec![Some(10); 8];
        first.push(Some(170));
        assert_eq!(reds(&file[..48 + 14]), first);
        first[8] = None;
        assert_eq!(reds(&file[..48 + 7]), first);

        // With nothing of it there is no picture, and nothing that fails.
        assert!(
            decode(&file[..48], [9, 9], false).is_none_or(|i| { i.rgba.iter().all(|b| *b == 0) })
        );
    }
}
