//! The little pictures in text from a system font.
//!
//! On the Mac, the font is a collection of 190 MB,
//! nearly all of it pictures in nine sizes, so only the tables that say which
//! sign is which are taken in, and each picture when it is shown.

use kobo_paint::files::decode_loose;
use kobo_paint::fonts::pictures::{Pictures, Room};
use kobo_paint::scene::Image;
#[cfg(not(target_os = "linux"))]
use rustybuzz::ttf_parser::{Face, RawFaceTables};
use rustybuzz::{shape, UnicodeBuffer};
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
#[cfg(not(target_os = "linux"))]
use std::fs::File;
#[cfg(not(target_os = "linux"))]
use std::os::unix::fs::FileExt;

#[cfg(not(target_os = "linux"))]
const FILE: &str = "/System/Library/Fonts/Apple Color Emoji.ttc";
/// Tables that are larger than this are not what they should be.
#[cfg(not(target_os = "linux"))]
const LARGEST: u32 = 8 << 20;
/// So many pictures are kept.
const KEPT: usize = 300;

#[derive(Default)]
pub struct Emoji {
    font: OnceCell<Option<Font>>,
    known: RefCell<HashMap<String, Option<u16>>>,
    images: RefCell<HashMap<(u16, u16), Option<Image>>>,
}
impl Emoji {
    fn font(&self) -> Option<&Font> {
        self.font.get_or_init(Font::open).as_ref()
    }
}
impl Pictures for Emoji {
    fn number(&self, sign: &str) -> Option<u16> {
        if let Some(n) = self.known.borrow().get(sign) {
            return *n;
        }
        let n = self.font().and_then(|f| f.number(sign));
        let mut known = self.known.borrow_mut();
        // A page can make up signs without end.
        if known.len() > 10_000 {
            known.clear();
        }
        known.insert(sign.into(), n);
        n
    }
    /// As the system does it: larger than the letters in small text, and the
    /// same as those from 24 on.
    fn room(&self, size: f32) -> Room {
        let over = (size - 16.0).clamp(0.0, 8.0);
        let (side, below, left) = match size {
            s if s <= 16.0 => (s * 1.25, s * 0.25, s * 0.029),
            s if s < 24.0 => (20.0 + over / 2.0, 4.0 - over / 8.0, 0.46 - over * 0.02),
            s => (s, s / 8.0, ((30.0 - s) * 0.05).max(0.0)),
        };
        Room {
            left,
            below,
            side,
            wide: side + left * 2.0,
        }
    }
    fn image(&self, number: u16, pixels: f32) -> Option<Image> {
        let font = self.font()?;
        let size = font.size_for(number, pixels)?;
        let key = (number, size.0);
        if let Some(known) = self.images.borrow().get(&key) {
            return known.clone();
        }
        let image = font.image(number, size);
        let mut all = self.images.borrow_mut();
        if all.len() >= KEPT {
            all.clear();
        }
        all.insert(key, image.clone());
        image
    }
}

#[cfg(not(target_os = "linux"))]
struct Font {
    file: File,
    face: rustybuzz::Face<'static>,
    glyphs: u16,
    /// Pixels of the pictures of a size, and where in the file that begins.
    sizes: Vec<(u16, u32)>,
}
#[cfg(target_os = "linux")]
pub const NOTO: &str = "/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf";

#[cfg(target_os = "linux")]
struct Font {
    face: rustybuzz::Face<'static>,
}

#[cfg(target_os = "linux")]
impl Font {
    fn open() -> Option<Font> {
        // Unlike Apple's collection, the Ubuntu font has a single strike.
        // Keep one copy per page process and read its CBDT table on demand.
        static BYTES: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
        let bytes = BYTES.get_or_init(|| std::fs::read(NOTO).ok()).as_deref()?;
        Some(Font {
            face: rustybuzz::Face::from_slice(bytes, 0)?,
        })
    }
    fn size_for(&self, glyph: u16, _: f32) -> Option<(u16, u32)> {
        let pic = self
            .face
            .glyph_raster_image(rustybuzz::ttf_parser::GlyphId(glyph), u16::MAX)?;
        Some((pic.pixels_per_em, 0))
    }
    fn image(&self, glyph: u16, (side, _): (u16, u32)) -> Option<Image> {
        let pic = self
            .face
            .glyph_raster_image(rustybuzz::ttf_parser::GlyphId(glyph), side)?;
        let mut image = decode_loose(pic.data, [pic.width.into(), pic.height.into()], false)?;
        if image.size.contains(&0) {
            return None;
        }
        // The painter reserves a square for every sign.
        let [w, h] = image.size.map(|n| n as usize);
        if w != h {
            let size = w.max(h);
            let bytes = image.rgba.len() / (w * h);
            let mut square = vec![0; size * size * bytes];
            for (y, row) in image.rgba.chunks_exact(w * bytes).enumerate() {
                let i = ((y + (size - h) / 2) * size + (size - w) / 2) * bytes;
                square[i..i + row.len()].copy_from_slice(row);
            }
            image.size = [size as u32; 2];
            image.rgba = square;
        }
        Some(image.into())
    }
}

impl Font {
    #[cfg(not(target_os = "linux"))]
    fn open() -> Option<Font> {
        let file = File::open(FILE).ok()?;
        // The first font of several in one file.
        let first = number(&file, 12)?;
        let count = number(&file, first + 4)? >> 16;
        let mut tables = HashMap::new();
        for i in 0..count.min(64) {
            let one = read(&file, first + 12 + i * 16, 16)?;
            let tag: [u8; 4] = one[..4].try_into().ok()?;
            let of =
                |at: usize| u32::from_be_bytes([one[at], one[at + 1], one[at + 2], one[at + 3]]);
            tables.insert(tag, (of(8), of(12)));
        }
        // There is one font, and it stays for as long as the page does.
        let table = |tag: &[u8; 4]| -> Option<&'static [u8]> {
            let (at, long) = *tables.get(tag)?;
            let all = (long <= LARGEST).then(|| read(&file, at, long))??;
            Some(Box::leak(all.into_boxed_slice()))
        };
        let face = Face::from_raw_tables(RawFaceTables {
            head: table(b"head")?,
            hhea: table(b"hhea")?,
            maxp: table(b"maxp")?,
            hmtx: table(b"hmtx"),
            cmap: table(b"cmap"),
            morx: table(b"morx"),
            ..RawFaceTables::default()
        });
        let face = face.ok()?;
        let glyphs = face.number_of_glyphs();
        let (at, _) = *tables.get(b"sbix")?;
        let count = number(&file, at + 4)?.min(32);
        let mut sizes = Vec::new();
        for i in 0..count {
            let from = at + number(&file, at + 8 + i * 4)?;
            sizes.push(((number(&file, from)? >> 16) as u16, from));
        }
        sizes.sort_unstable();
        Some(Font {
            file,
            face: rustybuzz::Face::from_face(face),
            glyphs,
            sizes,
        })
    }
    /// The one picture of a sign, however many letters it is written with.
    fn number(&self, sign: &str) -> Option<u16> {
        let mut text = UnicodeBuffer::new();
        text.push_str(sign);
        let shaped = shape(&self.face, &[], text);
        // What only says how the others are to be shown leaves nothing.
        let mut all = shaped.glyph_infos().iter().zip(shaped.glyph_positions());
        let mut seen = all.by_ref().filter(|(_, p)| p.x_advance > 0);
        let one = seen.next()?.0.glyph_id as u16;
        (seen.next().is_none() && one > 0 && self.size_for(one, 40.0).is_some()).then_some(one)
    }
    /// The smallest that is as large as this, or the largest. Flags are missing
    /// in some sizes.
    #[cfg(not(target_os = "linux"))]
    fn size_for(&self, glyph: u16, pixels: f32) -> Option<(u16, u32)> {
        let has = |s: &&(u16, u32)| self.file_of(glyph, s.1).is_some();
        let large = { self.sizes.iter() }.filter(|s| f32::from(s.0) >= pixels - 0.5);
        let large = large.clone().find(has);
        large.or(self.sizes.iter().rev().find(has)).copied()
    }
    /// Where the picture of a glyph is and how long it is.
    #[cfg(not(target_os = "linux"))]
    fn file_of(&self, glyph: u16, size: u32) -> Option<(u32, u32)> {
        let at = size + 4 + u32::from(glyph.min(self.glyphs)) * 4;
        let (from, to) = (number(&self.file, at)?, number(&self.file, at + 4)?);
        let long = to.checked_sub(from).filter(|n| (9..=LARGEST).contains(n))?;
        Some((size + from, long))
    }
    #[cfg(not(target_os = "linux"))]
    fn image(&self, glyph: u16, (side, size): (u16, u32)) -> Option<Image> {
        let of = |glyph| {
            let (at, long) = self.file_of(glyph, size)?;
            read(&self.file, at, long)
        };
        let mut all = of(glyph)?;
        let kind: [u8; 4] = all[4..8].try_into().ok()?;
        // Whoever looks the other way is another one turned around.
        if matches!(&kind, b"flip" | b"dupe") {
            all = of(u16::from_be_bytes([all[8], *all.get(9)?]))?;
        }
        if &all[4..8] != b"png " {
            return None;
        }
        let mut image = decode_loose(&all[8..], [side.into(); 2], false)?;
        if &kind == b"flip" {
            for row in image.rgba.chunks_exact_mut(image.size[0] as usize * 4) {
                for i in 0..row.len() / 8 {
                    for k in 0..4 {
                        row.swap(i * 4 + k, row.len() - (i + 1) * 4 + k);
                    }
                }
            }
        }
        Some(image.into())
    }
}
#[cfg(not(target_os = "linux"))]
fn read(file: &File, at: u32, long: u32) -> Option<Vec<u8>> {
    let mut out = vec![0; long as usize];
    file.read_exact_at(&mut out, at.into()).ok()?;
    Some(out)
}
#[cfg(not(target_os = "linux"))]
fn number(file: &File, at: u32) -> Option<u32> {
    let mut out = [0; 4];
    file.read_exact_at(&mut out, at.into()).ok()?;
    Some(u32::from_be_bytes(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_has_a_picture_for_each_sign_however_it_is_written() {
        let all = Emoji::default();
        let signs = ["😀", "🐨", "❤️", "👍🏽", "🇮🇳", "👨‍👩‍👧", "✅", "1️⃣", "👩🏽‍💻", "🏴‍☠️"];
        let mut numbers: Vec<_> = signs.iter().map(|s| all.number(s)).collect();
        assert!(numbers.iter().all(Option::is_some), "{numbers:?}");
        for (sign, n) in signs.iter().zip(numbers.iter().flatten()) {
            let image = all.image(*n, 39.0);
            let image = image.unwrap_or_else(|| panic!("no picture for {sign} {n}"));
            assert!(image.size[0] >= 40 && image.size[0] == image.size[1]);
            // Noto uses monochrome silhouettes for families and a black
            // and white pirate flag. They should still be fully drawn.
            if cfg!(target_os = "linux") && matches!(*sign, "👨‍👩‍👧" | "🏴‍☠️")
            {
                let visible = image.colors().filter(|c| c[3] > 0).count();
                assert!(visible > 1000, "{sign} {visible}");
                continue;
            }
            let colored = image.colors().filter(|c| c[3] > 0 && c[0] != c[2]).count();
            assert!(colored > 50, "{sign} {colored}");
        }
        numbers.sort_unstable();
        numbers.dedup();
        assert_eq!(numbers.len(), signs.len());
        assert_eq!([all.number("a"), all.number("")], [None, None]);
    }
    #[test]
    fn pictures_are_as_large_beside_letters_as_the_system_has_them() {
        let all = Emoji::default();
        let of = |s| {
            let r = all.room(s);
            [r.side, r.below, r.wide.ceil()]
        };
        assert_eq!(of(16.0), [20.0, 4.0, 21.0]);
        assert_eq!(of(20.0), [22.0, 3.5, 23.0]);
        assert_eq!(of(32.0), [32.0, 4.0, 32.0]);
    }
}
