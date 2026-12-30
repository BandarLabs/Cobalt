//! From the file of a picture to its pixels.
//!
//! A page may have photos of fifty megapixels, and the reader has room for
//! two or three of its own screens. So everything here is made as small as it
//! is shown while it is read, and how much that takes is worked out from the
//! first bytes of a file before any of it is taken.

mod jpeg;
mod moving;
mod others;
mod shrink;
#[cfg(all(test, feature = "compare"))]
mod tests;

use crate::careful::or_none;
use crate::scene::{Image, Loose};
pub use moving::frames;
use shrink::Shrink;

/// What reading one picture may take beside the picture itself. A photo that
/// comes in passes needs all of its parts at once, and is read smaller than it
/// is if there is no room for them.
const ROOM: usize = if cfg!(feature = "large") {
    160 << 20
} else {
    12 << 20
};
/// A picture has no more pixels than this. All of them are gone over, and a
/// small file can say that it has four thousand millions.
const PIXELS: usize = 100_000_000;

/// How large a picture is wanted, and what for.
#[derive(Clone, Copy)]
struct Order {
    need: [usize; 2],
    /// Nothing but greys can be shown.
    greys: bool,
    /// It is laid on white paper, and its rows are added up as numbers.
    paper: bool,
    /// What reading it may take beside the picture itself.
    room: usize,
    /// The most pixels of the kind that takes longest.
    avif: u64,
}
impl Order {
    /// Whether the brightness that a file keeps by itself will do. Paper gets
    /// the greys that its colors make, which a strong red or green tells from
    /// those.
    fn is_bright(self) -> bool {
        self.greys && !self.paper
    }
}

/// The first picture of a file, no larger than `need` in either direction. It
/// comes in greys when nothing else can be shown, or when it has no colors.
///
/// `None` for what is no picture, and for one that takes too much. The part
/// that has come of a file that was cut off is there, and the rest of it is
/// clear.
pub fn decode(file: &[u8], need: [u32; 2], greys: bool) -> Option<Image> {
    decode_loose(file, need, greys).map(Image::from)
}

/// The same as [`decode`] for a thread that is not the one which paints.
pub fn decode_loose(file: &[u8], need: [u32; 2], greys: bool) -> Option<Loose> {
    let way = or_none(|| Some(way(file)))?;
    let need = need.map(|n| n.max(1) as usize);
    let order = Order {
        need: if way > 4 { [need[1], need[0]] } else { need },
        greys,
        paper: false,
        room: ROOM,
        avif: kobo_avif::MOST_PIXELS,
    };
    let image = or_none(|| read(file, order)?.finish())?;
    let pixels = image.size[0] as usize * image.size[1] as usize;
    if way < 2 || pixels == 0 {
        return Some(image);
    }
    let each = image.rgba.len() / pixels;
    let (size, rgba) = turned(image.size, &image.rgba, each, way);
    Some(Loose { size, rgba })
}

/// What reading a picture for paper may take.
#[derive(Clone, Copy, Debug)]
pub struct Means {
    /// Bytes beside the picture itself.
    pub room: usize,
    /// The most pixels of an AVIF, which takes longest.
    pub avif: u64,
}

/// A picture on white paper: a grey for each pixel, or red, green and blue.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Sheet {
    pub size: [u32; 2],
    /// Bytes for each pixel: one or three.
    pub each: usize,
    pub pixels: Vec<u8>,
}
impl Sheet {
    /// The way up that a camera's number says, one to eight.
    #[must_use]
    pub fn turned(self, way: u8) -> Sheet {
        if !(2..=8).contains(&way) {
            return self;
        }
        let (size, pixels) = turned(self.size, &self.pixels, self.each, way);
        Sheet {
            size,
            pixels,
            ..self
        }
    }
}

/// The first picture of a file for whoever makes a file of it again: on white
/// paper, as it is stored and not turned, and no larger than `need` in either
/// direction.
///
/// It is for a picture that is wanted about twice as large as it is shown, so
/// that a finer filter can do the rest. That is why photos are not added up as
/// light here, as they are for a page. `None` for what [`decode`] does not read
/// either, and for icons.
pub fn on_paper(file: &[u8], need: [u32; 2], greys: bool, means: Means) -> Option<Sheet> {
    let order = Order {
        need: need.map(|n| n.max(1) as usize),
        greys,
        paper: true,
        room: means.room,
        avif: means.avif,
    };
    or_none(|| read(file, order)?.sheet())
}

fn way(file: &[u8]) -> u8 {
    if kobo_avif::is_avif(file) {
        return kobo_avif::Avif::open(file).map_or(1, |own| own.way);
    }
    match file.starts_with(b"\xff\xd8") || file.starts_with(crate::turn::PNG) {
        true => crate::turn::of(file),
        false => 1,
    }
}

/// The rows of a file as they are stored, made as small as they are wanted.
fn read(file: &[u8], order: Order) -> Option<Shrink> {
    if file.starts_with(b"\xff\xd8") {
        return jpeg::read(file, order);
    }
    if file.starts_with(crate::turn::PNG) {
        return others::png(file, order);
    }
    if file.starts_with(b"GIF8") {
        return others::gif(file, order);
    }
    if file.starts_with(b"RIFF") && file.get(8..12) == Some(b"WEBP") {
        return others::webp(file, order);
    }
    if kobo_avif::is_avif(file) {
        return others::avif(file, order);
    }
    if order.paper {
        return None;
    }
    others::icon(file, order)
}

/// A photo the way up it was taken.
fn turned(size: [u32; 2], own: &[u8], each: usize, way: u8) -> ([u32; 2], Vec<u8>) {
    let [w, h] = size.map(|n| n as usize);
    let size = if way > 4 { [h, w] } else { [w, h] };
    let mut out = Vec::with_capacity(own.len());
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
            out.extend_from_slice(&own[(y * w + x) * each..][..each]);
        }
    }
    (size.map(|n| n as u32), out)
}
