//! AVIF pictures, for pages that have them in no other form.
//!
//! They take the reader far longer than any other kind, so whoever chooses
//! among the files of a picture is to take another one where there is one.
//! What is decoded comes out row by row: a picture is mostly made smaller at
//! once, and one that is put together from tiles never has to be there whole.

mod boxes;
mod color;
#[cfg(test)]
mod tests;

use boxes::{Meaning, Meta, Tiles};
use color::Mix;
use heifer_av1_dec::{Decoder, FrameParser, NativePicture};

pub use boxes::is_avif;

/// The most pixels that a reader is to decode of one picture: the slowest of
/// them takes some seconds over so many.
pub const MOST_PIXELS: u64 = 3_000_000;

/// Why there is no picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The file ends too early. More of it may come.
    Cut,
    Broken,
    /// A kind of picture that is not read here.
    Strange,
    /// More pixels than were asked for.
    Large,
}
impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Fault::Cut => "the file ends too early",
            Fault::Broken => "the file is broken",
            Fault::Strange => "this kind of file is not read here",
            Fault::Large => "it has too many pixels",
        })
    }
}
impl std::error::Error for Fault {}

/// A picture whose pixels were not touched yet.
pub struct Avif<'a> {
    file: &'a [u8],
    meta: Meta<'a>,
    id: u32,
    /// As it is stored.
    pub size: [u32; 2],
    /// Which way up it is to be shown, one to eight as cameras count it.
    pub way: u8,
    /// Whether some of it can be seen through.
    pub is_clear: bool,
}

/// How large a picture is where it is shown, from the first bytes of a file.
///
/// # Errors
///
/// [`Fault::Cut`] while there are not enough of them.
pub fn size(file: &[u8]) -> Result<[u32; 2], Fault> {
    let own = Avif::open(file)?;
    let [w, h] = own.size;
    Ok(if own.way > 4 { [h, w] } else { [w, h] })
}

/// What rows are made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Order {
    /// Nothing but greys is wanted.
    pub greys: bool,
    /// The most pixels that are decoded.
    pub pixels: u64,
    /// The picture is made much smaller. What only smooths its finest parts
    /// is left out then, which takes a good part of the time.
    pub rough: bool,
}

impl<'a> Avif<'a> {
    /// # Errors
    ///
    /// [`Fault::Cut`] while what stands before the pixels is not there.
    pub fn open(file: &'a [u8]) -> Result<Avif<'a>, Fault> {
        if !is_avif(file) {
            return Err(if file.len() < 12 {
                Fault::Cut
            } else {
                Fault::Strange
            });
        }
        let meta = Meta::read(file)?;
        let main = meta.main().ok_or(Fault::Broken)?;
        Ok(Avif {
            file,
            id: main.id,
            size: main.size,
            way: main.way,
            is_clear: meta.alpha(main.id).is_some(),
            meta,
        })
    }

    /// All of it, and how many bytes each pixel has. See [`Self::rows`].
    ///
    /// # Errors
    ///
    /// There is no part of a picture that has a fault.
    pub fn whole(&self, order: Order) -> Result<(usize, Vec<u8>), Fault> {
        let (mut each, mut all) = (0, Vec::new());
        self.rows(order, &mut |bytes, row| {
            if all.is_empty() {
                // Exactly, as it would be twice too much at the end.
                all.reserve_exact(row.len() * self.size[1] as usize);
            }
            each = bytes;
            all.extend_from_slice(row);
        })?;
        Ok((each, all))
    }

    /// Decodes it and gives each row to `put`, from the top: a grey, a grey
    /// and its alpha, a color, or a color and its alpha for each pixel. How
    /// many bytes that is comes with the row.
    ///
    /// # Errors
    ///
    /// Rows that were given before one stay good.
    pub fn rows(&self, order: Order, put: &mut dyn FnMut(usize, &[u8])) -> Result<(), Fault> {
        let [w, h] = self.size.map(u64::from);
        if w * h > order.pixels {
            return Err(Fault::Large);
        }
        let tiles = self.meta.tiles(self.id, self.file)?;
        // One that is not as large as its picture is as good as none.
        let alpha = self.meta.alpha(self.id).and_then(|(id, is_darker)| {
            let own = self.meta.tiles(id, self.file).ok()?;
            (own.size == tiles.size).then_some((own, is_darker))
        });
        let mut own = Rows::new(&self.meta, self.file, tiles, order);
        own.means = self.meta.meaning(self.id);
        let mut alpha = alpha.map(|(tiles, is_darker)| {
            let alpha = Order {
                greys: true,
                ..order
            };
            (Rows::new(&self.meta, self.file, tiles, alpha), is_darker)
        });
        let (mut row, mut clear, mut line) = (Vec::new(), Vec::new(), Vec::new());
        for y in 0..self.size[1] as usize {
            let each = own.row(y, &mut row)?;
            let Some((alpha, is_darker)) = &mut alpha else {
                put(each, &row);
                continue;
            };
            alpha.bright(y, &mut clear)?;
            line.clear();
            for (p, a) in row.chunks_exact(each).zip(&clear) {
                let a = *a;
                for v in p {
                    line.push(match *is_darker && a > 0 {
                        true => (u32::from(*v) * 255 / u32::from(a)).min(255) as u8,
                        false => *v,
                    });
                }
                line.push(a);
            }
            put(each + 1, &line);
        }
        Ok(())
    }
}

/// The rows of one picture, with the tiles that are beside each other.
struct Rows<'a> {
    meta: &'a Meta<'a>,
    file: &'a [u8],
    tiles: Tiles,
    order: Order,
    means: Option<Meaning>,
    now: Option<(usize, Vec<NativePicture>, Mix)>,
    /// A row of brightness and of the two colors.
    parts: [Vec<u16>; 3],
}
impl<'a> Rows<'a> {
    fn new(meta: &'a Meta<'a>, file: &'a [u8], tiles: Tiles, order: Order) -> Rows<'a> {
        Rows {
            meta,
            file,
            tiles,
            order,
            means: None,
            now: None,
            parts: Default::default(),
        }
    }

    /// Gets the tiles that this row is in, and gives where it is in them.
    fn enter(&mut self, y: usize) -> Result<usize, Fault> {
        let high = self.tiles.each[1] as usize;
        let down = y / high;
        if self.now.as_ref().is_none_or(|n| n.0 != down) {
            // Those above are not needed any more, and must not be there
            // together with these.
            self.now = None;
            let first = down * self.tiles.across;
            let ids = &self.tiles.ids[first..first + self.tiles.across];
            let mut all = Vec::with_capacity(ids.len());
            let mut means = None;
            for id in ids {
                let (picture, own) = self.decode(*id)?;
                means.get_or_insert(own);
                all.push(picture);
            }
            let one = all.first().ok_or(Fault::Broken)?;
            let alike = |p: &NativePicture| {
                (p.bit_depth, p.subsampling_x, p.subsampling_y)
                    == (one.bit_depth, one.subsampling_x, one.subsampling_y)
                    && color::has_colors(p) == color::has_colors(one)
            };
            if !all.iter().all(alike) {
                return Err(Fault::Broken);
            }
            // What the file says outside counts more than what the picture
            // says inside.
            let means = self.means.or(means).ok_or(Fault::Broken)?;
            let mix = Mix::new(means, one.bit_depth);
            self.now = Some((down, all, mix));
        }
        Ok(y % high)
    }

    fn decode(&self, id: u32) -> Result<(NativePicture, Meaning), Fault> {
        let bytes = self.meta.bytes(id, self.file)?;
        let broken = |_| Fault::Broken;
        let parser = FrameParser::from_config(self.meta.settings(id)).map_err(broken)?;
        let mut parser = parser.with_operating_point(self.meta.version(id));
        let mut frames = parser.parse(&bytes).map_err(broken)?;
        // One for each layer, and a picture has no more than four of them.
        // Each takes the time of a whole picture.
        if frames.len() > 4 {
            return Err(Fault::Strange);
        }
        let each = self.tiles.each;
        let pixels = u64::from(each[0]) * u64::from(each[1]);
        for frame in &frames {
            let own = [frame.header.upscaled_width, frame.header.frame_height];
            // Seen before any memory is taken for it.
            if own[0] > each[0] || own[1] > each[1] {
                return Err(Fault::Broken);
            }
        }
        if let Some(last) = frames.last_mut() {
            // Nothing comes after it that needs it.
            last.header.refresh_frame_flags = 0;
        }
        // Without the colors a picture takes a good part less time. The one kind
        // whose brightness is not stored by itself needs them all.
        let of = |frame: &heifer_av1_dec::CodedFrame| Meaning {
            matrix: u16::from(frame.sequence.color.matrix_coefficients),
            full: frame.sequence.color.full_range,
        };
        let means = self.means.or(frames.last().map(of));
        let alone = self.order.greys && means.is_some_and(|m| Mix::new(m, 8).is_bright());
        let mut decoder = Decoder::new()
            .with_max_pixels(pixels)
            .with_luma_alone(alone)
            .without_filters(self.order.rough);
        let mut shown = None;
        for frame in &frames {
            if let Some(picture) = decoder.decode_native(frame).map_err(broken)? {
                shown = Some((picture, of(frame)));
            }
        }
        let shown = shown.filter(|s| [s.0.width, s.0.height] == each);
        shown.ok_or(Fault::Broken)
    }

    /// One part of a row over all of its tiles, and how many of it there are.
    fn gather(&mut self, part: usize, y: usize) -> Result<usize, Fault> {
        let (_, all, _) = self.now.as_ref().ok_or(Fault::Broken)?;
        let to = &mut self.parts[part];
        to.clear();
        for p in all {
            let y = y >> usize::from(p.subsampling_y && part > 0);
            color::lay(p, part, y, to);
        }
        let half = usize::from(all[0].subsampling_x && part > 0);
        let count = (self.tiles.size[0] as usize + half) >> half;
        // The last tile may stand out.
        to.truncate(count);
        (to.len() == count).then_some(half).ok_or(Fault::Broken)
    }

    /// The brightness of each pixel, or how much of it is seen.
    fn bright(&mut self, y: usize, row: &mut Vec<u8>) -> Result<(), Fault> {
        let y = self.enter(y)?;
        self.gather(0, y)?;
        let (_, _, mix) = self.now.as_ref().ok_or(Fault::Broken)?;
        row.clear();
        row.extend(self.parts[0].iter().map(|v| mix.grey(*v)));
        Ok(())
    }

    /// Fills `row` and gives how many bytes each pixel has.
    fn row(&mut self, y: usize, row: &mut Vec<u8>) -> Result<usize, Fault> {
        let line = self.enter(y)?;
        let (_, all, mix) = self.now.as_ref().ok_or(Fault::Broken)?;
        if !color::has_colors(&all[0]) || (self.order.greys && mix.is_bright()) {
            self.bright(y, row)?;
            return Ok(1);
        }
        self.gather(0, line)?;
        self.gather(1, line)?;
        let half = self.gather(2, line)?;
        let (_, _, mix) = self.now.as_ref().ok_or(Fault::Broken)?;
        let [bright, blue, red] = &self.parts;
        row.clear();
        if half == 0 {
            for ((y, u), v) in bright.iter().zip(blue).zip(red) {
                row.extend(mix.color([*y, *u, *v]));
            }
            return Ok(3);
        }
        for (x, y) in bright.iter().enumerate() {
            // Each color stands in the middle of two pixels, and gives a
            // quarter to the one beside it.
            let i = x / 2;
            let beside = match x % 2 {
                0 => i.saturating_sub(1),
                _ => (i + 1).min(blue.len() - 1),
            };
            let mid = |p: &[u16]| (p[i] * 3 + p[beside] + 2) / 4;
            row.extend(mix.color([*y, mid(blue), mid(red)]));
        }
        Ok(3)
    }
}
