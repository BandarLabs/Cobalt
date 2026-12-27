//! Turning a downloaded picture into one the reader can show.
//!
//! The reader decodes JPEG and PNG and nothing else, its panel is 1072 by
//! 1448 on the reference model, and most of them show sixteen greys. A page
//! serves WebP at four times that width in full colour, so every picture is
//! decoded here, fitted to the panel, turned grey unless the owner asked to
//! keep colour, and written in whichever of the two formats is smaller for
//! what it shows.
//!
//! All of this happens on the reader too, where a photograph of a camera has
//! no room as a whole. So a file is read by its rows and added up to twice the
//! size it is shown at, and the finer filter goes from there.

use std::io::Cursor;

use image::{
    DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, Limits, Pixel as _,
};
use kobo_paint::files::{on_paper, Sheet};

/// The largest picture decoded, in pixels. A 12 megapixel photograph is
/// common; a 40 megapixel one is a poster, and past that is a page trying
/// to exhaust memory.
const MAX_SOURCE_PIXELS: u64 = 40_000_000;

/// What reading one picture may take.
#[derive(Clone, Copy)]
struct Means {
    /// For those that are read by their rows.
    rows: kobo_paint::files::Means,
    /// The most pixels of one that has to be there as a whole.
    whole: u64,
}

/// A reader leaves an application 256 MB, and a page takes a good part of
/// that. This keeps every picture within 30 or so.
const READER: Means = Means {
    rows: kobo_paint::files::Means {
        room: 20 << 20,
        avif: kobo_avif::MOST_PIXELS,
    },
    whole: 2_500_000,
};

const COMPUTER: Means = Means {
    rows: kobo_paint::files::Means {
        room: 512 << 20,
        avif: MAX_SOURCE_PIXELS,
    },
    whole: MAX_SOURCE_PIXELS,
};

const HERE: Means = if cfg!(target_arch = "arm") {
    READER
} else {
    COMPUTER
};

/// Pictures smaller than this on their short side are icons, rules and
/// spacers, not illustrations.
const MIN_SHORT_SIDE: u32 = 24;

/// Pictures with fewer pixels than a 64 by 64 square are badges and avatars.
const MIN_AREA: u64 = 64 * 64;

/// Good enough that a photograph shows no blocks on the panel, small enough
/// that a dozen of them fit comfortably in a book.
const JPEG_QUALITY: u8 = 85;

/// A picture ready to go into the book.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Prepared {
    pub bytes: Vec<u8>,
    pub media_type: &'static str,
    pub extension: &'static str,
    pub width: u32,
    pub height: u32,
}

/// Why a picture was left out.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Unusable {
    /// Not a format that could be decoded here, or damaged.
    Undecodable,
    /// Bigger than anything worth decoding.
    TooBig,
    /// So small it is an icon or a tracking pixel.
    TooSmall,
    /// Decoded, but could not be written again.
    Unencodable,
}

/// The largest size `source` can be drawn at on `panel` without being
/// enlarged or changing shape.
#[must_use]
pub fn fitted(source: (u32, u32), panel: (u32, u32)) -> (u32, u32) {
    let (width, height) = source;
    if width <= panel.0 && height <= panel.1 {
        return source;
    }
    // Compare the two scale factors without floating point: width-limited
    // when panel.0 / width <= panel.1 / height.
    let width_limited =
        u64::from(panel.0) * u64::from(height) <= u64::from(panel.1) * u64::from(width);
    if width_limited {
        let scaled = u64::from(height) * u64::from(panel.0) / u64::from(width);
        (panel.0, u32::try_from(scaled).unwrap_or(panel.1).max(1))
    } else {
        let scaled = u64::from(width) * u64::from(panel.1) / u64::from(height);
        (u32::try_from(scaled).unwrap_or(panel.0).max(1), panel.1)
    }
}

/// Refuses a picture by its size alone, before there are any pixels of it.
fn check(width: u32, height: u32, most: u64) -> Result<(), Unusable> {
    let pixels = u64::from(width) * u64::from(height);
    if pixels > most {
        return Err(Unusable::TooBig);
    }
    if width.min(height) < MIN_SHORT_SIDE || pixels < MIN_AREA {
        return Err(Unusable::TooSmall);
    }
    Ok(())
}

/// What the first bytes of a file say of its picture.
struct Head {
    /// As it is stored.
    size: (u32, u32),
    /// The number of a camera for how it was held, one to eight.
    way: u8,
    /// A lossless source may be line art, where a PNG is both smaller and
    /// sharper than a JPEG; a JPEG source is a photograph already.
    maybe_line_art: bool,
}

fn head(bytes: &[u8]) -> Result<Head, Unusable> {
    if kobo_avif::is_avif(bytes) {
        let own = kobo_avif::Avif::open(bytes).map_err(|_| Unusable::Undecodable)?;
        return Ok(Head {
            size: (own.size[0], own.size[1]),
            way: own.way,
            maybe_line_art: true,
        });
    }
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| Unusable::Undecodable)?;
    let format = reader.format().ok_or(Unusable::Undecodable)?;
    if !matches!(
        format,
        ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::Gif | ImageFormat::WebP
    ) {
        return Err(Unusable::Undecodable);
    }
    let mut decoder = reader.into_decoder().map_err(|_| Unusable::Undecodable)?;
    Ok(Head {
        size: decoder.dimensions(),
        way: decoder
            .orientation()
            .map_or(1, image::metadata::Orientation::to_exif),
        maybe_line_art: format != ImageFormat::Jpeg,
    })
}

/// The few files that cannot be read by their rows, read whole.
fn read_whole(bytes: &[u8], colour: bool) -> Result<Sheet, Unusable> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| Unusable::Undecodable)?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(HERE.rows.room as u64);
    reader.limits(limits);
    let image = whole_on_paper(reader.decode().map_err(|_| Unusable::Undecodable)?);
    let size = [image.width(), image.height()];
    Ok(if colour {
        Sheet {
            size,
            each: 3,
            pixels: image.into_rgb8().into_raw(),
        }
    } else {
        Sheet {
            size,
            each: 1,
            pixels: image.into_luma8().into_raw(),
        }
    })
}

/// Lays a picture with transparency on white paper, which is what the page
/// behind it was. Left transparent, a black logo on a clear background turns
/// into a black square once the alpha is dropped.
fn whole_on_paper(image: DynamicImage) -> DynamicImage {
    if !image.color().has_alpha() {
        return image;
    }
    let mut rgba = image.into_rgba8();
    for pixel in rgba.pixels_mut() {
        let alpha = u16::from(pixel[3]);
        for channel in 0..3 {
            let value = u16::from(pixel[channel]);
            // value * alpha + 255 * (255 - alpha), divided by 255.
            let blended = (value * alpha + 255 * (255 - alpha) + 127) / 255;
            pixel[channel] = u8::try_from(blended).unwrap_or(u8::MAX);
        }
        pixel[3] = 255;
    }
    DynamicImage::ImageRgba8(rgba)
}

/// How far a pixel may stray from the tone of a mat and still be part of
/// it. A mat is drawn to look like card, with a grain to it, and a lossy
/// format adds its own.
const MAT_TOLERANCE: u8 = 20;

/// How many pixels of a row or a column may stray further than that and
/// leave it a row of mat, as a divisor of its length: one in a hundred, for
/// the odd dark speck in the grain.
const MAT_SPECKS: u32 = 100;

/// A mat at least this light is paper already and is left alone: trimming
/// white from a diagram changes nothing a reader sees.
const PAPER: u8 = 247;

/// The least of each side a mat takes, as a divisor of that side: a
/// fiftieth. A thinner flat edge is a border the photographer chose.
const LEAST_MAT: u32 = 50;

/// How much of each side of a picture is a mat: left, top, right, bottom.
///
/// A mat is a flat tone that is not white, all the way round, the same on
/// every side. All four are needed. A flat band on one side is sky, or a
/// table top, and is the picture.
fn mat_of(sheet: &Sheet) -> Option<(u32, u32, u32, u32)> {
    let [width, height] = sheet.size;
    if width < 64 || height < 64 {
        return None;
    }
    let grey = |x: u32, y: u32| {
        let at = (y as usize * width as usize + x as usize) * sheet.each;
        match sheet.pixels.get(at..at + sheet.each) {
            Some(&[red, green, blue]) => image::Rgb([red, green, blue]).to_luma()[0],
            Some(&[grey]) => grey,
            _ => PAPER,
        }
    };
    let tone = grey(0, 0);
    if tone >= PAPER {
        return None;
    }
    let strays = |x: u32, y: u32| grey(x, y).abs_diff(tone) > MAT_TOLERANCE;
    let within = |strayed: usize, length: u32| {
        u32::try_from(strayed).unwrap_or(u32::MAX) <= length / MAT_SPECKS
    };
    let flat_row = |y: u32| within((0..width).filter(|x| strays(*x, y)).count(), width);
    let flat_column = |x: u32| within((0..height).filter(|y| strays(x, *y)).count(), height);
    let top = (0..height).take_while(|y| flat_row(*y)).count();
    let bottom = (0..height).rev().take_while(|y| flat_row(*y)).count();
    let left = (0..width).take_while(|x| flat_column(*x)).count();
    let right = (0..width).rev().take_while(|x| flat_column(*x)).count();
    let sides = [left, top, right, bottom].map(|side| u32::try_from(side).unwrap_or(u32::MAX));
    let [left, top, right, bottom] = sides;
    let wide_enough = left.min(right) >= (width / LEAST_MAT).max(2)
        && top.min(bottom) >= (height / LEAST_MAT).max(2);
    let leaves_a_picture =
        left.saturating_add(right) < width / 2 && top.saturating_add(bottom) < height / 2;
    (wide_enough && leaves_a_picture).then_some((left, top, right, bottom))
}

/// Takes a mat off a picture.
///
/// Some pages serve their pictures already mounted: the photograph inset in
/// a flat grey card, as it is drawn on the page. On a panel of sixteen greys
/// the card is a pale box round every picture, the picture inside it is a
/// fifth smaller than it could be, and no rule about how a figure is drawn
/// can remove it, because it is part of the file.
fn without_mat(sheet: Sheet) -> Sheet {
    let Some((left, top, right, bottom)) = mat_of(&sheet) else {
        return sheet;
    };
    let size = [sheet.size[0] - left - right, sheet.size[1] - top - bottom];
    let row = sheet.size[0] as usize * sheet.each;
    let own = left as usize * sheet.each..(left + size[0]) as usize * sheet.each;
    let rows = sheet.pixels.chunks_exact(row).skip(top as usize);
    let rows = rows.take(size[1] as usize);
    Sheet {
        size,
        each: sheet.each,
        pixels: rows.flat_map(|row| &row[own.clone()]).copied().collect(),
    }
}

/// How many pixels of the source a part of the smaller picture stands for.
fn stands_for(part: u32, small: u32, source: u32) -> u32 {
    let (part, small, source) = (u64::from(part), u64::from(small), u64::from(source));
    u32::try_from((part * source + small / 2) / small.max(1)).unwrap_or(u32::MAX)
}

/// The picture as it is shown on a panel of `panel` pixels: on white paper,
/// without a mat, fitted, and the way up it was taken.
fn shown(
    bytes: &[u8],
    head: &Head,
    panel: (u32, u32),
    colour: bool,
    means: Means,
) -> Result<Sheet, Unusable> {
    // All of this is about the picture as it is stored.
    let on_its_side = head.way > 4;
    let panel = if on_its_side {
        (panel.1, panel.0)
    } else {
        panel
    };
    let (width, height) = fitted(head.size, panel);
    // A mat takes less than half of each side, so that what it leaves is
    // still as fine as it is shown.
    let twice = [width.saturating_mul(2), height.saturating_mul(2)];
    let sheet = match on_paper(bytes, twice, !colour, means.rows) {
        Some(sheet) => sheet,
        None if u64::from(head.size.0) * u64::from(head.size.1) > means.whole => {
            return Err(Unusable::TooBig)
        }
        None if kobo_avif::is_avif(bytes) => return Err(Unusable::Undecodable),
        None => read_whole(bytes, colour)?,
    };
    let all = sheet.size;
    let sheet = without_mat(sheet);
    let from = (sheet.size[0], sheet.size[1]);
    let to = fitted(
        (
            stands_for(from.0, all[0], head.size.0),
            stands_for(from.1, all[1], head.size.1),
        ),
        panel,
    );
    let sheet = if from == to {
        sheet
    } else {
        let pixels = if sheet.each == 3 {
            kobo_image::scaled::<3>(&sheet.pixels, from, to)
        } else {
            kobo_image::scaled::<1>(&sheet.pixels, from, to)
        };
        Sheet {
            size: [to.0, to.1],
            each: sheet.each,
            pixels,
        }
    };
    Ok(sheet.turned(head.way))
}

/// Prepares one picture for a panel of `panel` pixels.
///
/// # Errors
///
/// [`Unusable`] when the picture cannot be read, is too large to decode, is
/// an icon or a pixel, or cannot be written again.
pub fn prepare(bytes: &[u8], panel: (u32, u32), colour: bool) -> Result<Prepared, Unusable> {
    prepare_within(bytes, panel, colour, HERE)
}

fn prepare_within(
    bytes: &[u8],
    panel: (u32, u32),
    colour: bool,
    means: Means,
) -> Result<Prepared, Unusable> {
    let head = head(bytes)?;
    check(head.size.0, head.size.1, MAX_SOURCE_PIXELS)?;
    let maybe_line_art = head.maybe_line_art;
    let sheet = shown(bytes, &head, panel, colour, means)?;
    let [width, height] = sheet.size;
    let raw = sheet.pixels;
    let colour_type = if colour {
        image::ExtendedColorType::Rgb8
    } else {
        image::ExtendedColorType::L8
    };

    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY)
        .write_image(&raw, width, height, colour_type)
        .map_err(|_| Unusable::Unencodable)?;
    if maybe_line_art {
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new_with_quality(
            &mut png,
            image::codecs::png::CompressionType::Best,
            image::codecs::png::FilterType::Adaptive,
        )
        .write_image(&raw, width, height, colour_type)
        .map_err(|_| Unusable::Unencodable)?;
        // A chart or a diagram compresses better losslessly and keeps its
        // edges; a photograph saved as PNG is several times the JPEG. A
        // little extra size is worth paying for sharp lines.
        if png.len() <= jpeg.len() + jpeg.len() / 4 {
            return Ok(Prepared {
                bytes: png,
                media_type: "image/png",
                extension: "png",
                width,
                height,
            });
        }
    }
    Ok(Prepared {
        bytes: jpeg,
        media_type: "image/jpeg",
        extension: "jpg",
        width,
        height,
    })
}

/// How dark the place of a picture that is still coming is: a shade a panel
/// of sixteen greys has, light enough that words are what is seen.
const PLACE_SHADE: u8 = 0xEE;

/// The place of a picture that is still on its way, as large as a picture of
/// `size` will be drawn, or nothing when one so small would be left out.
#[must_use]
pub fn blank(size: (u32, u32), panel: (u32, u32)) -> Option<Prepared> {
    let (width, height) = size;
    let pixels = u64::from(width) * u64::from(height);
    if width.min(height) < MIN_SHORT_SIDE || pixels < MIN_AREA {
        return None;
    }
    let (width, height) = fitted(size, panel);
    let area = usize::try_from(u64::from(width) * u64::from(height)).ok()?;
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new_with_quality(
        &mut bytes,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Up,
    )
    .write_image(
        &vec![PLACE_SHADE; area],
        width,
        height,
        image::ExtendedColorType::L8,
    )
    .ok()?;
    Some(Prepared {
        bytes,
        media_type: "image/png",
        extension: "png",
        width,
        height,
    })
}

/// A PNG already made for the panel, or nothing when it is not one.
#[must_use]
pub fn as_it_is(bytes: &[u8], panel: (u32, u32)) -> Option<Prepared> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    let header = bytes.strip_prefix(SIGNATURE)?;
    if header.get(4..8)? != b"IHDR" {
        return None;
    }
    let side = |at: usize| {
        let four = header.get(at..at + 4)?;
        Some(u32::from_be_bytes(four.try_into().ok()?))
    };
    let (width, height) = (side(8)?, side(12)?);
    (width > 0 && height > 0 && width <= panel.0 && height <= panel.1).then(|| Prepared {
        bytes: bytes.to_vec(),
        media_type: "image/png",
        extension: "png",
        width,
        height,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn a_picture_made_for_the_panel_is_kept_and_a_larger_one_is_not() {
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(&[200; 60], 20, 3, image::ExtendedColorType::L8)
            .expect("a png");
        let kept = as_it_is(&png, (1072, 1448)).expect("kept");
        assert_eq!((kept.width, kept.height), (20, 3));
        assert_eq!(kept.bytes, png);
        assert!(as_it_is(&png, (10, 10)).is_none());
        assert!(as_it_is(b"GIF89a", (1072, 1448)).is_none());
    }

    /// A photograph-like picture: smooth noise in every channel.
    pub(crate) fn photograph(width: u32, height: u32, format: image::ImageFormat) -> Vec<u8> {
        let image = image::RgbImage::from_fn(width, height, |x, y| {
            let noise =
                (x.wrapping_mul(7919) ^ y.wrapping_mul(104_729)).wrapping_mul(2_654_435_761);
            let byte = |shift: u32| u8::try_from((noise >> shift) & 0xff).unwrap_or(0);
            image::Rgb([byte(0), byte(8), byte(16)])
        });
        let mut out = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(image)
            .write_to(&mut out, format)
            .expect("encodes");
        out.into_inner()
    }

    /// A chart-like picture: flat colour and hard edges, with transparency.
    pub(crate) fn diagram(width: u32, height: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_fn(width, height, |x, y| {
            if (x / 40 + y / 40) % 2 == 0 {
                image::Rgba([200, 30, 30, 255])
            } else {
                image::Rgba([0, 0, 0, 0])
            }
        });
        let mut out = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(image)
            .write_to(&mut out, image::ImageFormat::Png)
            .expect("encodes");
        out.into_inner()
    }

    #[test]
    fn an_avif_photograph_becomes_one_that_books_have() {
        let file = include_bytes!("../../kobo-avif/samples/tiles.avif");
        let ready = prepare(file, (150, 1448), false).expect("a picture");
        assert_eq!((ready.width, ready.height), (150, 100));
        assert!(image::load_from_memory(&ready.bytes).is_ok());
        assert_eq!(
            prepare(&file[..900], (150, 1448), false),
            Err(Unusable::Undecodable)
        );
    }

    #[test]
    fn a_photograph_of_a_camera_is_read_in_the_room_a_reader_has() {
        let file = photograph(6000, 4000, ImageFormat::Jpeg);
        let ready = prepare_within(&file, (1072, 1448), false, READER).expect("a picture");
        assert_eq!((ready.width, ready.height), (1072, 714));
        // What is kept of it before the last filter is twice what is shown.
        let kept = on_paper(&file, [2144, 1428], false, READER.rows).expect("a picture");
        assert_eq!(kept.pixels.len(), 2144 * 1428 * 3);
    }

    #[test]
    fn a_picture_read_by_its_rows_looks_as_one_that_is_read_whole() {
        // Slopes and edges, in strong colours.
        let picture = image::RgbImage::from_fn(1500, 1000, |x, y| {
            let slope = |by: u32| u8::try_from((x * by + y) / 24 % 200).unwrap_or(0);
            image::Rgb([1, 2, 3].map(slope))
        });
        let mut file = Cursor::new(Vec::new());
        let picture = DynamicImage::ImageRgb8(picture);
        picture.write_to(&mut file, ImageFormat::Png).unwrap();
        let file = file.into_inner();
        let head = head(&file).unwrap();
        for colour in [true, false] {
            let got = shown(&file, &head, (500, 700), colour, READER).unwrap();
            let want = picture.resize_exact(500, 333, image::imageops::FilterType::Lanczos3);
            let want = if colour {
                want.to_rgb8().into_raw()
            } else {
                want.to_luma8().into_raw()
            };
            assert_eq!((got.size, got.pixels.len()), ([500, 333], want.len()));
            let far = got.pixels.iter().zip(&want);
            let far: usize = far.map(|(a, b)| usize::from(a.abs_diff(*b))).sum();
            assert!(far < want.len() * 2, "{far} of {}", want.len());
        }
    }

    #[test]
    fn a_picture_wider_than_the_panel_is_scaled_to_its_width() {
        assert_eq!(fitted((2144, 1000), (1072, 1448)), (1072, 500));
        assert_eq!(fitted((1000, 2896), (1072, 1448)), (500, 1448));
    }

    #[test]
    fn a_picture_that_already_fits_is_never_enlarged() {
        assert_eq!(fitted((300, 200), (1072, 1448)), (300, 200));
    }

    #[test]
    fn a_large_colour_photograph_becomes_a_grey_jpeg_that_fits_the_panel() {
        let prepared = prepare(
            &photograph(2400, 1600, image::ImageFormat::Jpeg),
            (1072, 1448),
            false,
        )
        .expect("a photograph is usable");
        assert_eq!(prepared.media_type, "image/jpeg");
        assert_eq!((prepared.width, prepared.height), (1072, 714));
        let decoded = image::load_from_memory(&prepared.bytes).expect("decodes");
        assert_eq!(decoded.color(), image::ColorType::L8);
    }

    #[test]
    fn colour_is_kept_when_asked_for() {
        let prepared = prepare(
            &photograph(400, 300, image::ImageFormat::Png),
            (1072, 1448),
            true,
        )
        .expect("a photograph is usable");
        let decoded = image::load_from_memory(&prepared.bytes).expect("decodes");
        assert_eq!(decoded.color(), image::ColorType::Rgb8);
        assert_eq!((prepared.width, prepared.height), (400, 300));
    }

    #[test]
    fn a_flat_diagram_stays_a_png_and_its_transparency_becomes_white() {
        let prepared = prepare(&diagram(400, 400), (1072, 1448), false).expect("usable");
        assert_eq!(prepared.media_type, "image/png");
        let decoded = image::load_from_memory(&prepared.bytes)
            .expect("decodes")
            .to_luma8();
        // A transparent square, which would have been black once the alpha
        // channel was dropped.
        assert_eq!(decoded.get_pixel(60, 10)[0], 255);
    }

    #[test]
    fn a_webp_or_gif_from_the_page_is_converted_to_a_format_the_reader_decodes() {
        for format in [image::ImageFormat::WebP, image::ImageFormat::Gif] {
            let prepared =
                prepare(&photograph(320, 240, format), (1072, 1448), false).expect("usable");
            assert!(matches!(prepared.media_type, "image/jpeg" | "image/png"));
            assert!(image::load_from_memory(&prepared.bytes).is_ok());
        }
    }

    #[test]
    fn a_picture_on_its_way_is_given_the_place_it_will_take() {
        let panel = (1072, 1448);
        let place = blank((2000, 1000), panel).expect("a place");
        let come = prepare(
            &photograph(2000, 1000, image::ImageFormat::Jpeg),
            panel,
            false,
        )
        .expect("a picture");
        assert_eq!((place.width, place.height), (come.width, come.height));
        assert!(place.bytes.len() < 20_000, "{}", place.bytes.len());
        assert!(blank((40, 40), panel).is_none(), "an icon is left out");
    }

    #[test]
    fn tracking_pixels_and_icons_are_refused() {
        let pixel = photograph(1, 1, image::ImageFormat::Gif);
        assert_eq!(
            prepare(&pixel, (1072, 1448), false),
            Err(Unusable::TooSmall)
        );
        let icon = photograph(48, 48, image::ImageFormat::Png);
        assert_eq!(prepare(&icon, (1072, 1448), false), Err(Unusable::TooSmall));
        let rule = photograph(900, 4, image::ImageFormat::Png);
        assert_eq!(prepare(&rule, (1072, 1448), false), Err(Unusable::TooSmall));
    }

    #[test]
    fn something_that_is_not_a_picture_is_refused() {
        assert_eq!(
            prepare(b"<html>not found</html>", (1072, 1448), false),
            Err(Unusable::Undecodable)
        );
        assert_eq!(
            prepare(&[], (1072, 1448), false),
            Err(Unusable::Undecodable)
        );
    }

    fn sheet(image: image::RgbImage) -> Sheet {
        Sheet {
            size: [image.width(), image.height()],
            each: 3,
            pixels: image.into_raw(),
        }
    }

    /// A photograph `inner` in size set in a flat card of `tone`, `border`
    /// wide on every side, with the grain a lossy format leaves in it.
    fn mounted(inner: (u32, u32), border: u32, tone: u8) -> Sheet {
        let (width, height) = (inner.0 + 2 * border, inner.1 + 2 * border);
        sheet(image::RgbImage::from_fn(width, height, |x, y| {
            let inside = x >= border && x < width - border && y >= border && y < height - border;
            let noise =
                (x.wrapping_mul(7919) ^ y.wrapping_mul(104_729)).wrapping_mul(2_654_435_761);
            if inside {
                let byte = |shift: u32| u8::try_from((noise >> shift) & 0xff).unwrap_or(0);
                image::Rgb([byte(0), byte(8), byte(16)])
            } else {
                let grain = u8::try_from(noise % 7).unwrap_or(0);
                image::Rgb([tone - grain; 3])
            }
        }))
    }

    #[test]
    fn a_grey_card_round_a_photograph_is_taken_off() {
        let trimmed = without_mat(mounted((600, 400), 60, 228));
        assert_eq!(trimmed.size, [600, 400]);
    }

    #[test]
    fn a_white_margin_is_paper_already_and_is_left() {
        let kept = without_mat(mounted((600, 400), 60, 255));
        assert_eq!(kept.size, [720, 520]);
    }

    #[test]
    fn a_flat_band_on_one_side_is_the_picture_and_is_left() {
        // A photograph under a flat grey sky: flat along the top, and
        // nowhere else.
        let sky = sheet(image::RgbImage::from_fn(600, 400, |x, y| {
            if y < 120 {
                image::Rgb([200; 3])
            } else {
                let noise =
                    (x.wrapping_mul(7919) ^ y.wrapping_mul(104_729)).wrapping_mul(2_654_435_761);
                let byte = u8::try_from(noise & 0xff).unwrap_or(0);
                image::Rgb([byte; 3])
            }
        }));
        let kept = without_mat(sky);
        assert_eq!(kept.size, [600, 400]);
    }

    #[test]
    fn a_hairline_border_is_the_photographers_and_is_left() {
        let kept = without_mat(mounted((600, 400), 3, 120));
        assert_eq!(kept.size, [606, 406]);
    }

    #[test]
    fn a_card_with_a_caption_drawn_on_it_is_not_mostly_picture_and_is_left() {
        // More card than photograph: what is inside is small print on a
        // ground, and trimming to it would enlarge a label.
        let kept = without_mat(mounted((200, 100), 200, 180));
        assert_eq!(kept.size, [600, 500]);
    }
}
