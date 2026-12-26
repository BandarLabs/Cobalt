//! From the file of a picture to its pixels.
//!
//! A page may have photos of fifty megapixels, and the reader has room for
//! two or three of its own screens. So everything here is made as small as it
//! is shown while it is read, and how much that takes is worked out from the
//! first bytes of a file before any of it is taken.

mod jpeg;
mod others;
mod shrink;
#[cfg(all(test, feature = "compare"))]
mod tests;

use crate::scene::Image;

/// What reading one picture may take beside the picture itself.
const ROOM: usize = 12 << 20;
/// A picture has no more pixels than this. All of them are gone over, and a
/// small file can say that it has four thousand millions.
const PIXELS: usize = 100_000_000;

/// How large a picture is wanted, and whether nothing but greys can be shown.
#[derive(Clone, Copy)]
struct Order {
    need: [usize; 2],
    greys: bool,
}

/// The first picture of a file, no larger than `need` in either direction. It
/// comes in greys when nothing else can be shown, or when it has no colors.
///
/// `None` for what is no picture, and for one that takes too much. The part
/// that has come of a file that was cut off is there, and the rest of it is
/// clear.
pub fn decode(file: &[u8], need: [u32; 2], greys: bool) -> Option<Image> {
    let need = need.map(|n| n.max(1) as usize);
    let order = Order { need, greys };
    let is_photo = file.starts_with(b"\xff\xd8");
    if is_photo || file.starts_with(crate::turn::PNG) {
        let way = crate::turn::of(file);
        let need = if way > 4 { [need[1], need[0]] } else { need };
        let order = Order { need, greys };
        let image = match is_photo {
            true => jpeg::read(file, order),
            false => others::png(file, order),
        };
        return Some(turned(image?, way));
    }
    if file.starts_with(b"GIF8") {
        return others::gif(file, order);
    }
    if file.starts_with(b"RIFF") && file.get(8..12) == Some(b"WEBP") {
        return others::webp(file, order);
    }
    if kobo_avif::is_avif(file) {
        return others::avif(file, need, greys);
    }
    others::icon(file, order)
}

/// A photo the way up it was taken.
fn turned(image: Image, way: u8) -> Image {
    let Some(each) = image.each().filter(|_| way > 1) else {
        return image;
    };
    let [w, h] = image.size.map(|n| n as usize);
    let size = if way > 4 { [h, w] } else { [w, h] };
    let mut out = Vec::with_capacity(image.rgba.len());
    for y in 0..size[1] {
        for x in 0..size[0] {
            let (x, y) = match way {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (y, h - 1 - x),
                7 => (w - 1 - y, h - 1 - x),
                _ => (w - 1 - y, x),
            };
            out.extend_from_slice(&image.rgba[(y * w + x) * each..][..each]);
        }
    }
    Image {
        size: size.map(|n| n as u32),
        rgba: out.into(),
    }
}
