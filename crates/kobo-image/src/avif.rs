//! The kind of picture that some sites have and nothing else.
//!
//! It takes the reader three times as long as a JPEG of the same size, so it is
//! read up to fewer pixels than the others.

use crate::ImageError;
use image::metadata::Orientation;
use image::{DynamicImage, GrayAlphaImage, GrayImage, RgbImage, RgbaImage};
use kobo_avif::{Avif, Fault, Order, MOST_PIXELS};

fn told(fault: Fault, size: [u32; 2]) -> ImageError {
    match fault {
        Fault::Large => ImageError::TooManyPixels {
            pixels: u64::from(size[0]) * u64::from(size[1]),
        },
        other => ImageError::Undecodable(other.to_string()),
    }
}

/// How large it is seen.
pub fn size(bytes: &[u8]) -> Result<(u32, u32), ImageError> {
    let [width, height] = kobo_avif::size(bytes).map_err(|fault| told(fault, [0; 2]))?;
    if u64::from(width) * u64::from(height) > MOST_PIXELS {
        return Err(told(Fault::Large, [width, height]));
    }
    Ok((width, height))
}

pub fn decode(bytes: &[u8], greys: bool) -> Result<DynamicImage, ImageError> {
    let picture = Avif::open(bytes).map_err(|fault| told(fault, [0; 2]))?;
    let [width, height] = picture.size;
    let order = Order {
        greys,
        pixels: MOST_PIXELS,
        rough: false,
    };
    let (each, all) = picture
        .whole(order)
        .map_err(|fault| told(fault, picture.size))?;
    let image = match each {
        1 => GrayImage::from_raw(width, height, all).map(DynamicImage::ImageLuma8),
        2 => GrayAlphaImage::from_raw(width, height, all).map(DynamicImage::ImageLumaA8),
        3 => RgbImage::from_raw(width, height, all).map(DynamicImage::ImageRgb8),
        _ => RgbaImage::from_raw(width, height, all).map(DynamicImage::ImageRgba8),
    };
    let mut image =
        image.ok_or_else(|| ImageError::Undecodable("the picture is not its own size".into()))?;
    if let Some(way) = Orientation::from_exif(picture.way) {
        image.apply_orientation(way);
    }
    Ok(image)
}

#[cfg(test)]
mod tests {
    use crate::{decode, decode_colour, size, stands_upright, ImageError};

    const PLAIN: &[u8] = include_bytes!("../../kobo-avif/samples/444.avif");
    const TURNED: &[u8] = include_bytes!("../../kobo-avif/samples/turned.avif");
    const CLEAR: &[u8] = include_bytes!("../../kobo-avif/samples/clear.avif");

    #[test]
    fn a_turned_picture_is_decoded_the_way_up_it_is_seen() {
        assert_eq!(size(PLAIN), Ok((60, 44)));
        assert_eq!(size(TURNED), Ok((44, 60)));
        assert!(stands_upright(PLAIN) && !stands_upright(TURNED));
        let (plain, turned) = (decode(PLAIN).unwrap(), decode(TURNED).unwrap());
        assert_eq!((turned.width(), turned.height()), (44, 60));
        for (x, y) in [(0, 0), (43, 0), (43, 59), (7, 30)] {
            let seen = turned.grey()[y * 44 + x];
            let stored = plain.grey()[x * 60 + 59 - y];
            assert!(seen.abs_diff(stored) < 12, "{x} {y}: {seen} {stored}");
        }
    }

    #[test]
    fn what_can_be_seen_through_lies_on_white_paper_in_greys_and_in_colour() {
        let (grey, colour) = (decode(CLEAR).unwrap(), decode_colour(CLEAR).unwrap());
        assert_eq!(grey.colour(), None);
        assert_eq!(colour.colour().unwrap().len(), 60 * 44 * 3);
        assert!(grey.grey().contains(&255));
        // The file's own brightness weighs green a little less than the greys
        // made from colours do, 21 of 255 at most in this picture.
        let apart = |(a, b): (&u8, &u8)| a.abs_diff(*b);
        let most = grey.grey().iter().zip(colour.grey()).map(apart).max();
        assert!(most.unwrap() < 24, "{most:?}");
    }

    #[test]
    fn a_file_that_ends_too_early_says_so() {
        let cut = &PLAIN[..PLAIN.len() - 20];
        assert_eq!(
            decode(cut),
            Err(ImageError::Undecodable("the file ends too early".into()))
        );
    }
}
