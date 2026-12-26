//! Making a picture small enough to keep and simple enough to draw.

use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, ImageFormat, ImageReader, Limits, Rgb, RgbImage};
use std::io::Cursor;

/// The widest and tallest a picture is kept. It stands on a page beside
/// words, and most readers are little wider than this.
const WIDE: u32 = 900;
const TALL: u32 = 1100;
/// Anything smaller than this either way is an icon or a flag.
const SMALLEST: u32 = 40;
const QUALITY: u8 = 72;

/// Turns a picture into a small JPEG on white paper.
///
/// `None` for anything that is not a picture this can read, which is what a
/// page simply goes without.
pub(crate) fn prepared(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(12_000);
    limits.max_image_height = Some(12_000);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let picture = reader.decode().ok()?;
    if picture.width() < SMALLEST || picture.height() < SMALLEST {
        return None;
    }
    let picture = if picture.width() > WIDE || picture.height() > TALL {
        picture.resize(WIDE, TALL, FilterType::Lanczos3)
    } else {
        picture
    };
    let paper = on_paper(&picture);
    let mut out = Cursor::new(Vec::new());
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, QUALITY);
    paper.write_with_encoder(encoder).ok()?;
    Some(out.into_inner())
}

/// Whether a file is a picture this can read, by its first bytes.
pub(crate) fn is_picture(bytes: &[u8]) -> bool {
    matches!(
        image::guess_format(bytes),
        Ok(ImageFormat::Gif | ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP)
    )
}

/// Lays a picture over white, because a diagram drawn in black on nothing
/// would otherwise come out black on black.
fn on_paper(picture: &DynamicImage) -> RgbImage {
    if !picture.color().has_alpha() {
        return picture.to_rgb8();
    }
    let (width, height) = picture.dimensions();
    let source = picture.to_rgba8();
    let mut paper = RgbImage::new(width, height);
    for (to, from) in paper.pixels_mut().zip(source.pixels()) {
        let [red, green, blue, alpha] = from.0;
        let over = |ink: u8| {
            let ink = u32::from(ink) * u32::from(alpha) + 255 * (255 - u32::from(alpha));
            u8::try_from(ink / 255).unwrap_or(u8::MAX)
        };
        *to = Rgb([over(red), over(green), over(blue)]);
    }
    paper
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn png(width: u32, height: u32, pixel: [u8; 4]) -> Vec<u8> {
        let picture = RgbaImage::from_pixel(width, height, Rgba(pixel));
        let mut out = Cursor::new(Vec::new());
        picture
            .write_to(&mut out, ImageFormat::Png)
            .expect("memory is writable");
        out.into_inner()
    }

    #[test]
    fn a_large_picture_is_made_to_fit_and_keeps_its_shape() {
        let made = prepared(&png(1800, 900, [0, 0, 0, 255])).expect("it is a picture");
        let read = image::load_from_memory(&made).expect("it is a JPEG");
        assert_eq!((read.width(), read.height()), (900, 450));
        assert!(is_picture(&made));
    }

    #[test]
    fn nothing_behind_a_drawing_comes_out_as_paper() {
        let made = prepared(&png(60, 60, [0, 0, 0, 0])).expect("it is a picture");
        let read = image::load_from_memory(&made)
            .expect("it is a JPEG")
            .to_rgb8();
        assert!(read.get_pixel(30, 30).0.iter().all(|shade| *shade > 250));
    }

    #[test]
    fn icons_and_files_that_are_not_pictures_are_left_out() {
        assert!(prepared(&png(16, 16, [0, 0, 0, 255])).is_none());
        assert!(prepared(b"<svg></svg>").is_none());
        assert!(!is_picture(b"<svg></svg>"));
    }
}
