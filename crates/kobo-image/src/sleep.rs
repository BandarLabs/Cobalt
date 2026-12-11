//! A picture prepared for a reader to show while it sleeps.
//!
//! Prepared once, when it is chosen, on the reader by Settings or on a
//! computer by `kobo wallpaper choose`, and the same way in both places so a
//! choice looks alike wherever it was made. The runtime only copies the
//! result to the panel: sleep has to be quick and certain, and it has no
//! decoder of its own.

use crate::{decode, decode_colour, ImageError, Picture};

/// How a picture meets a panel of another shape.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Border {
    /// Covers the panel, centred, cropping equally from the sides that
    /// overhang.
    #[default]
    None,
    /// All of the picture, centred inside a white border at least this many
    /// pixels wide, the border widening on the sides it does not reach.
    White(u32),
}

/// `bytes` as the sleeping picture of a panel `width` by `height`: placed
/// as `border` says, its greys reduced to the panel's sixteen with the grain
/// spread rather than banded, and when `colour` each colour channel set on
/// one of the sixteen steps a colour panel shows.
///
/// # Errors
///
/// Returns an error when `bytes` is not a picture this crate decodes.
pub fn prepare(
    bytes: &[u8],
    (width, height): (u32, u32),
    colour: bool,
    border: Border,
) -> Result<Picture, ImageError> {
    let decoded = if colour {
        decode_colour(bytes)?
    } else {
        decode(bytes)?
    };
    let mut picture = placed(&decoded, (width, height), border)?;
    picture.dither(16);
    if let Some(plane) = picture.colour.as_mut() {
        for channel in plane.iter_mut() {
            *channel = (*channel).saturating_add(8) / 17 * 17;
        }
    }
    Ok(picture)
}

/// `picture` on a panel `width` by `height`, placed as `border` says, with
/// nothing reduced: what a thumbnail shows before the picture is chosen.
///
/// # Errors
///
/// Returns an error when the panel has no size.
pub fn placed(
    picture: &Picture,
    (width, height): (u32, u32),
    border: Border,
) -> Result<Picture, ImageError> {
    let Border::White(mat) = border else {
        return picture.cover(width, height);
    };
    let mat = mat.min(width / 4).min(height / 4);
    let inner = picture.fit_enlarging(width - 2 * mat, height - 2 * mat)?;
    let left = (width - inner.width()) / 2;
    let top = (height - inner.height()) / 2;
    let place = |source: &[u8], depth: usize| {
        let row = width as usize * depth;
        let mut canvas = vec![u8::MAX; row * height as usize];
        let line = inner.width() as usize * depth;
        for (y, source_row) in source.chunks_exact(line).enumerate() {
            let at = (top as usize + y) * row + left as usize * depth;
            canvas[at..at + line].copy_from_slice(source_row);
        }
        canvas
    };
    match inner.colour() {
        Some(rgb) => Picture::from_rgb(width, height, place(rgb, 3)),
        None => Picture::from_grey(width, height, place(inner.grey(), 1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32, grey: u8) -> Vec<u8> {
        crate::encode_png_grey(width, height, &vec![grey; (width * height) as usize]).unwrap()
    }

    #[test]
    fn a_borderless_picture_covers_the_panel_on_its_sixteen_greys() {
        let picture = prepare(&png(400, 300, 100), (1072, 1448), false, Border::None).unwrap();
        assert_eq!((picture.width(), picture.height()), (1072, 1448));
        assert!(picture.colour().is_none());
        assert!(picture.grey().iter().all(|grey| grey % 17 == 0));
    }

    #[test]
    fn a_bordered_picture_keeps_all_of_itself_inside_white() {
        let picture = prepare(&png(400, 300, 0), (1072, 1448), false, Border::White(47)).unwrap();
        let at = |x: usize, y: usize| picture.grey()[y * 1072 + x];
        // The border at every edge, wider above and below a wide picture.
        assert_eq!(at(10, 724), u8::MAX);
        assert_eq!(at(1061, 724), u8::MAX);
        assert_eq!(at(536, 300), u8::MAX);
        assert_eq!(at(536, 724), 0);
    }

    #[test]
    fn a_colour_picture_keeps_only_the_steps_a_colour_panel_shows() {
        let rgb: Vec<u8> = (0..64 * 64)
            .flat_map(|i: u32| [u8::try_from(i % 256).unwrap(), 40, 200])
            .collect();
        let bytes = crate::encode_png_rgb(64, 64, &rgb).unwrap();
        let picture = prepare(&bytes, (120, 160), true, Border::None).unwrap();
        assert!(picture
            .colour()
            .unwrap()
            .iter()
            .all(|channel| channel % 17 == 0));
    }

    #[test]
    fn something_that_is_not_a_picture_is_refused() {
        assert!(prepare(b"not a picture", (1072, 1448), false, Border::None).is_err());
    }
}
