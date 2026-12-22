//! Turning pictures from the network into something an E Ink panel can show.
//!
//! Three steps, deliberately separate, because each one can fail or be refused
//! on its own: decode what arrived, fit it to the space the layout gave it, and
//! reduce it to the greys the panel can actually hold.
//!
//! Decoding is the one place in this project where bytes from a stranger are
//! parsed by code nobody here wrote, so the caps below are not decoration. A
//! JPEG header is a few bytes and can claim any size it likes; without a
//! ceiling on the decoded pixel count a hostile (or merely enormous) image
//! takes the reader's memory and, on a device with no swap and no fan, the
//! reader with it.

mod resample;
pub mod sleep;

use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{
    DynamicImage, ImageBuffer, ImageDecoder, ImageEncoder, ImageReader, Luma, Rgb, RgbImage,
};
use std::fmt;
use std::io::Cursor;

/// The most compressed bytes a picture may arrive as.
///
/// Comfortably above a book cover or a photograph at panel size, and far below
/// anything worth streaming to a device like this.
pub const MAX_SOURCE_BYTES: usize = 4 * 1024 * 1024;

/// The most pixels a picture may decode to, whatever its header claims.
///
/// Four times the panel, so a source larger than the screen is still allowed
/// (downscaling a big photograph is exactly what this is for) while a header
/// claiming forty thousand square is refused before a buffer is allocated.
pub const MAX_PIXELS: u64 = 4 * 1072 * 1448;

/// How far [`Picture::fit_enlarging`] will blow a small picture up.
///
/// Three is where a 190 pixel book cover stops being lettering on a 300 pixel
/// per inch panel. Past it the halftone that follows has nothing left to
/// resolve and the result reads as a decoding fault.
pub const MAX_ENLARGEMENT: u32 = 3;

/// How many greys a panel can hold, unless a caller knows better.
///
/// Sixteen is what this family of controllers drives, and it is the number
/// that makes dithering worth doing: at 256 the reduction is invisible, and at
/// two everything becomes a woodcut.
pub const PANEL_GREYS: u8 = 16;

/// Wraps grey panel bytes up as a PNG.
///
/// The other direction from everything else here, and it exists for one
/// reason: a frame off the panel is 1072 by 1448 bytes of raw grey, which is
/// not a thing a person can look at or an agent can read. A screenshot that
/// has to be converted before it can be opened is a screenshot nobody takes.
///
/// Greyscale, eight bit, no palette -- the same shape the surface already
/// holds, so this is an encode and not a conversion.
///
/// # Errors
///
/// Returns [`ImageError::Undecodable`] when `grey` is not exactly
/// `width * height` bytes, and [`ImageError::TooManyPixels`] past
/// [`MAX_PIXELS`].
pub fn encode_png_grey(width: u32, height: u32, grey: &[u8]) -> Result<Vec<u8>, ImageError> {
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MAX_PIXELS {
        return Err(ImageError::TooManyPixels { pixels });
    }
    if grey.len() as u64 != pixels {
        return Err(ImageError::Undecodable(format!(
            "{} bytes for a {width} by {height} frame, which needs {pixels}",
            grey.len()
        )));
    }
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(grey, width, height, image::ExtendedColorType::L8)
        .map_err(|error| ImageError::Undecodable(error.to_string()))?;
    Ok(png)
}

/// Wraps colour panel bytes up as a PNG: three bytes per pixel, red, green,
/// blue, the layout a colour frame off the simulator or the panel holds.
///
/// # Errors
///
/// Returns [`ImageError::Undecodable`] when `rgb` is not exactly
/// `width * height * 3` bytes, and [`ImageError::TooManyPixels`] past
/// [`MAX_PIXELS`].
pub fn encode_png_rgb(width: u32, height: u32, rgb: &[u8]) -> Result<Vec<u8>, ImageError> {
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MAX_PIXELS {
        return Err(ImageError::TooManyPixels { pixels });
    }
    if rgb.len() as u64 != pixels * 3 {
        return Err(ImageError::Undecodable(format!(
            "{} bytes for a {width} by {height} colour frame, which needs {}",
            rgb.len(),
            pixels * 3
        )));
    }
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(rgb, width, height, image::ExtendedColorType::Rgb8)
        .map_err(|error| ImageError::Undecodable(error.to_string()))?;
    Ok(png)
}

/// How a picture should occupy the rectangle a component assigned to it.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum FitMode {
    /// Show the whole picture and leave any remainder as paper.
    #[default]
    Contain,
    /// Contain, but enlarge small sources by at most [`MAX_ENLARGEMENT`].
    ContainEnlarging,
    /// Fill the rectangle exactly, cropping equal amounts from opposite edges.
    Cover,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ImageError {
    /// More compressed bytes than [`MAX_SOURCE_BYTES`].
    TooManyBytes { bytes: usize },
    /// More pixels than [`MAX_PIXELS`].
    TooManyPixels { pixels: u64 },
    /// Nothing here recognises this as a picture.
    UnknownFormat,
    /// The decoder rejected the bytes, in its own words: "this is not a
    /// picture" and "this picture is truncated" are different things to the
    /// person looking at the screen.
    Undecodable(String),
    /// A fit was asked for into a box with no area.
    EmptyBox,
}

impl fmt::Display for ImageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooManyBytes { bytes } => write!(
                formatter,
                "the picture is {bytes} bytes, and {MAX_SOURCE_BYTES} is the most that is read"
            ),
            Self::TooManyPixels { pixels } => write!(
                formatter,
                "the picture claims {pixels} pixels, and {MAX_PIXELS} is the most that is decoded"
            ),
            Self::UnknownFormat => {
                write!(formatter, "this is not a picture in any format read here")
            }
            Self::Undecodable(why) => write!(formatter, "the picture could not be read: {why}"),
            Self::EmptyBox => write!(formatter, "a picture cannot be fitted into no space at all"),
        }
    }
}

impl std::error::Error for ImageError {}

/// One picture, in the form the panel has use for: eight bit grey, one byte
/// per pixel, top row first, no padding, and beside it, when the picture was
/// read for a panel that can show it, the same pixels in colour.
///
/// The grey is always there and is the same layout the drawing surface uses,
/// so painting one is a copy rather than a conversion. The colour is three
/// bytes per pixel, red, green, blue, and is present only for pictures made
/// by [`decode_colour`] or [`Picture::from_rgb`]; every other path produces a
/// picture that is grey and nothing else, exactly as before colour existed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Picture {
    width: u32,
    height: u32,
    grey: Vec<u8>,
    colour: Option<Vec<u8>>,
}

impl Picture {
    /// Copies a bounded source rectangle without enlarging or altering its colors.
    ///
    /// # Errors
    /// Refuses empty or out-of-bounds rectangles before allocating a result.
    pub fn crop(&self, x: u32, y: u32, width: u32, height: u32) -> Result<Self, ImageError> {
        if width == 0 || height == 0 {
            return Err(ImageError::EmptyBox);
        }
        if x.checked_add(width).is_none_or(|end| end > self.width)
            || y.checked_add(height).is_none_or(|end| end > self.height)
        {
            return Err(ImageError::Undecodable(
                "the crop is outside the page".into(),
            ));
        }
        checked_pixels(width, height)?;
        let plane = |source: &[u8], channels: usize| {
            let mut out = Vec::with_capacity(width as usize * height as usize * channels);
            for row in y..y + height {
                let start = (row as usize * self.width as usize + x as usize) * channels;
                out.extend_from_slice(&source[start..start + width as usize * channels]);
            }
            out
        };
        Ok(Self {
            width,
            height,
            grey: plane(&self.grey, 1),
            colour: self.colour.as_ref().map(|c| plane(c, 3)),
        })
    }

    /// Builds a picture from grey bytes that are already the right shape.
    ///
    /// # Errors
    ///
    /// Returns [`ImageError::TooManyPixels`] when the dimensions exceed
    /// [`MAX_PIXELS`], and [`ImageError::Undecodable`] when `grey` is not
    /// exactly `width * height` bytes.
    pub fn from_grey(width: u32, height: u32, grey: Vec<u8>) -> Result<Self, ImageError> {
        let pixels = u64::from(width) * u64::from(height);
        if pixels > MAX_PIXELS {
            return Err(ImageError::TooManyPixels { pixels });
        }
        if grey.len() as u64 != pixels {
            return Err(ImageError::Undecodable(format!(
                "{} bytes for a {width} by {height} picture, which needs {pixels}",
                grey.len()
            )));
        }
        Ok(Self {
            width,
            height,
            grey,
            colour: None,
        })
    }

    /// Builds a colour picture from red, green, blue bytes, deriving the grey
    /// the same way [`decode`] would have.
    ///
    /// # Errors
    ///
    /// Returns [`ImageError::TooManyPixels`] when the dimensions exceed
    /// [`MAX_PIXELS`], and [`ImageError::Undecodable`] when `rgb` is not
    /// exactly `width * height * 3` bytes.
    pub fn from_rgb(width: u32, height: u32, rgb: Vec<u8>) -> Result<Self, ImageError> {
        let pixels = checked_pixels(width, height)?;
        if rgb.len() as u64 != pixels * 3 {
            return Err(ImageError::Undecodable(format!(
                "{} bytes for a {width} by {height} colour picture, which needs {}",
                rgb.len(),
                pixels * 3
            )));
        }
        let source = RgbImage::from_raw(width, height, rgb)
            .ok_or_else(|| ImageError::Undecodable("the picture is not its own size".to_owned()))?;
        let grey = image::imageops::grayscale(&source);
        Ok(Self {
            width,
            height,
            grey: grey.into_raw(),
            colour: Some(source.into_raw()),
        })
    }

    /// The pixels in colour, three bytes each, row by row from the top, when
    /// the picture was read for a colour panel.
    #[must_use]
    pub fn colour(&self) -> Option<&[u8]> {
        self.colour.as_deref()
    }

    /// The colour bytes, giving up the picture; `None` for a grey one.
    #[must_use]
    pub fn into_colour(self) -> Option<Vec<u8>> {
        self.colour
    }

    /// The same picture with its colour discarded.
    #[must_use]
    pub fn into_grey_picture(mut self) -> Self {
        self.colour = None;
        self
    }

    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// The pixels, one grey byte each, row by row from the top.
    #[must_use]
    pub fn grey(&self) -> &[u8] {
        &self.grey
    }

    /// Hand both planes to the runtime without copying RGB artwork.
    #[must_use]
    pub fn into_planes(self) -> (Vec<u8>, Option<Vec<u8>>) {
        (self.grey, self.colour)
    }

    #[must_use]
    pub fn into_grey(self) -> Vec<u8> {
        self.grey
    }

    /// The largest size that fits inside `width` by `height` without changing
    /// the shape of the picture.
    ///
    /// Separate from [`Picture::fit`] so a layout can ask how much room a
    /// picture will really take before deciding to give it any. A cover is
    /// taller than it is wide and a screenshot is wider than it is tall, and a
    /// row that reserves a square for both wastes most of it on one of them.
    #[must_use]
    pub fn size_within(&self, width: u32, height: u32) -> (u32, u32) {
        if self.width == 0 || self.height == 0 || width == 0 || height == 0 {
            return (0, 0);
        }
        let by_width = u64::from(width) * u64::from(self.height);
        let by_height = u64::from(height) * u64::from(self.width);
        // Whichever edge runs out first decides, and the other is derived from
        // it, so the ratio survives exactly rather than to within rounding on
        // both axes independently.
        if by_width <= by_height {
            let scaled = by_width / u64::from(self.width);
            (width, u32::try_from(scaled).unwrap_or(height).max(1))
        } else {
            let scaled = by_height / u64::from(self.height);
            (u32::try_from(scaled).unwrap_or(width).max(1), height)
        }
    }

    /// Scales the picture to sit inside `width` by `height`, keeping its shape.
    ///
    /// A picture smaller than the box is returned untouched rather than blown
    /// up. On a panel with no colour and a slow refresh an enlarged thumbnail
    /// reads as a fault, while a small picture reads as a small picture.
    ///
    /// # Errors
    ///
    /// Returns [`ImageError::EmptyBox`] when the box has no area.
    pub fn fit(&self, width: u32, height: u32) -> Result<Self, ImageError> {
        if width == 0 || height == 0 {
            return Err(ImageError::EmptyBox);
        }
        if self.width <= width && self.height <= height {
            return Ok(self.clone());
        }
        // Lanczos rather than nearest or triangle, inside `scaled_to`.
        // Lettering on a book cover is the usual subject, and it is the only
        // filter here that keeps it legible at a third of its original size.
        self.scaled_to(width, height)
    }

    /// Scales the picture to fill `width` by `height` as closely as its shape
    /// allows, enlarging it by up to [`MAX_ENLARGEMENT`] if it is smaller.
    ///
    /// [`Picture::fit`] is the right answer for a picture shown at whatever
    /// size it happens to be. This is the right answer for a picture given a
    /// cell of its own: a book cover published at 190 by 300 sits in a third of
    /// a portrait tile on a 300 pixel-per-inch panel and reads as a stamp
    /// somebody dropped in an empty box. Enlargement is bounded because past
    /// three times a cover stops being lettering and becomes a blur, and the
    /// remainder is left as margin rather than smeared.
    ///
    /// # Errors
    ///
    /// Returns [`ImageError::EmptyBox`] when the box has no area.
    pub fn fit_enlarging(&self, width: u32, height: u32) -> Result<Self, ImageError> {
        if width == 0 || height == 0 {
            return Err(ImageError::EmptyBox);
        }
        let ceiling_width = self.width.saturating_mul(MAX_ENLARGEMENT);
        let ceiling_height = self.height.saturating_mul(MAX_ENLARGEMENT);
        self.scaled_to(width.min(ceiling_width), height.min(ceiling_height))
    }

    /// [`Picture::fit_enlarging`] for a whole page, with a resampler that is
    /// several times quicker and a little softer than Lanczos. A page is
    /// megapixels, shrunk once for each turn of it; a cover is small and keeps
    /// the better filter.
    ///
    /// # Errors
    ///
    /// Returns [`ImageError::EmptyBox`] when the box has no area.
    pub fn fit_page(&self, width: u32, height: u32) -> Result<Self, ImageError> {
        if width == 0 || height == 0 {
            return Err(ImageError::EmptyBox);
        }
        let (to_width, to_height) = self.size_within(
            width.min(self.width.saturating_mul(MAX_ENLARGEMENT)),
            height.min(self.height.saturating_mul(MAX_ENLARGEMENT)),
        );
        if to_width == 0 || to_height == 0 {
            return Err(ImageError::EmptyBox);
        }
        if (to_width, to_height) == (self.width, self.height) {
            return Ok(self.clone());
        }
        checked_pixels(to_width, to_height)?;
        let size = |w: u32, h: u32| (w as usize, h as usize);
        let (from, to) = (size(self.width, self.height), size(to_width, to_height));
        Ok(match &self.colour {
            // The grey of a colour page is taken from the shrunk colour: one
            // pass, as in `scaled_to`.
            Some(colour) => {
                Self::from_rgb(to_width, to_height, resample::resize(colour, from, to, 3))?
            }
            None => Self::from_grey(
                to_width,
                to_height,
                resample::resize(&self.grey, from, to, 1),
            )?,
        })
    }

    /// Prepares a picture with an explicit, discoverable fit policy.
    ///
    /// This is the preferred entry point for application code; the older
    /// `fit` methods remain available for source compatibility.
    ///
    /// # Errors
    ///
    /// Returns [`ImageError::EmptyBox`] for a zero-sized target and
    /// [`ImageError::TooManyPixels`] before an oversized result is allocated.
    pub fn prepare(&self, width: u32, height: u32, mode: FitMode) -> Result<Self, ImageError> {
        match mode {
            FitMode::Contain => self.fit(width, height),
            FitMode::ContainEnlarging => self.fit_enlarging(width, height),
            FitMode::Cover => self.cover(width, height),
        }
    }

    /// Fills `width` by `height`, preserving aspect ratio and cropping from the
    /// centre. Useful for tile artwork and full-bleed hero images where empty
    /// bands are more distracting than losing the outer edge of a photograph.
    ///
    /// # Errors
    ///
    /// Returns [`ImageError::EmptyBox`] for a zero-sized target and
    /// [`ImageError::TooManyPixels`] before an oversized result is allocated.
    pub fn cover(&self, width: u32, height: u32) -> Result<Self, ImageError> {
        checked_pixels(width, height)?;
        if width == 0 || height == 0 || self.width == 0 || self.height == 0 {
            return Err(ImageError::EmptyBox);
        }
        let width_limited =
            u64::from(width) * u64::from(self.height) >= u64::from(height) * u64::from(self.width);
        let (scaled_width, scaled_height) = if width_limited {
            (
                width,
                div_ceil(u64::from(width) * u64::from(self.height), self.width),
            )
        } else {
            (
                div_ceil(u64::from(height) * u64::from(self.width), self.height),
                height,
            )
        };
        checked_pixels(scaled_width, scaled_height)?;
        let source = image::GrayImage::from_raw(self.width, self.height, self.grey.clone())
            .ok_or_else(|| ImageError::Undecodable("the picture is not its own size".to_owned()))?;
        let scaled =
            image::imageops::resize(&source, scaled_width, scaled_height, FilterType::Lanczos3);
        let left = (scaled_width - width) / 2;
        let top = (scaled_height - height) / 2;
        let cropped = image::imageops::crop_imm(&scaled, left, top, width, height).to_image();
        let mut picture = Self::from_grey(width, height, cropped.into_raw())?;
        if let Some(colour) = &self.colour {
            let source =
                RgbImage::from_raw(self.width, self.height, colour.clone()).ok_or_else(|| {
                    ImageError::Undecodable("the colour is not its own size".to_owned())
                })?;
            let scaled =
                image::imageops::resize(&source, scaled_width, scaled_height, FilterType::Lanczos3);
            let cropped = image::imageops::crop_imm(&scaled, left, top, width, height).to_image();
            picture.colour = Some(cropped.into_raw());
        }
        Ok(picture)
    }

    /// Resamples to the largest size inside the box, in either direction.
    fn scaled_to(&self, width: u32, height: u32) -> Result<Self, ImageError> {
        let (target_width, target_height) = self.size_within(width, height);
        if target_width == 0 || target_height == 0 {
            return Err(ImageError::EmptyBox);
        }
        if target_width == self.width && target_height == self.height {
            return Ok(self.clone());
        }
        checked_pixels(target_width, target_height)?;
        // The planes are read in place: a page is megabytes, and a copy of
        // each just to hand it to the resampler is time a Kobo notices.
        if let Some(colour) = &self.colour {
            // The grey of a colour picture is taken from the resampled colour,
            // which costs one pass instead of a second Lanczos over the page.
            let source = ImageBuffer::<Rgb<u8>, &[u8]>::from_raw(self.width, self.height, colour)
                .ok_or_else(|| {
                ImageError::Undecodable("the colour is not its own size".to_owned())
            })?;
            let scaled =
                image::imageops::resize(&source, target_width, target_height, FilterType::Lanczos3);
            return Self::from_rgb(target_width, target_height, scaled.into_raw());
        }
        let source = ImageBuffer::<Luma<u8>, &[u8]>::from_raw(self.width, self.height, &self.grey)
            .ok_or_else(|| ImageError::Undecodable("the picture is not its own size".to_owned()))?;
        let scaled =
            image::imageops::resize(&source, target_width, target_height, FilterType::Lanczos3);
        Ok(Self {
            width: target_width,
            height: target_height,
            grey: scaled.into_raw(),
            colour: None,
        })
    }

    /// Takes out of the grey plane the fine diagonal detail that beats
    /// against a colour panel's filter, and leaves the rest as sharp as it was.
    ///
    /// For a colour panel showing grey art: its colour filter runs in
    /// diagonal stripes about three pixels apart, and a screentone or hatching
    /// with detail near that pitch on the diagonal comes out as rainbow
    /// fringes whatever the controller is told. A blur takes that out but
    /// softens lettering with it. This is a notch instead: twice over, it
    /// subtracts the part of the picture the 3 x 3 kernel `(-1 2 -1) / 4`
    /// across and then down picks out, which is nothing at all for detail
    /// that runs straight across or straight down (most strokes, panel
    /// borders, hatching on the square) and most of it near a third of a
    /// cycle per pixel on both diagonals. The two strengths put the notch's
    /// two zeros either side of the filter's pitch, so it is wide enough for
    /// tones a little off it. The colour plane, if any, is left alone.
    // Every value stays well inside sixteen bits in sixteenths of a grey,
    // and is clamped to a grey at the end.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub fn soften(&mut self) {
        let (width, height) = (self.width as usize, self.height as usize);
        if width < 3 || height < 3 {
            return;
        }
        let mut plane: Vec<i16> = self.grey.iter().map(|&v| i16::from(v) * 16).collect();
        for tenths in [14, 24] {
            take_checker(&mut plane, width, height, tenths);
        }
        for (grey, &value) in self.grey.iter_mut().zip(&plane) {
            *grey = ((i32::from(value) + 8) >> 4).clamp(0, 255) as u8;
        }
    }

    /// Reduces the picture to `levels` evenly spaced greys, spreading what is
    /// lost into the pixels not yet visited.
    ///
    /// Floyd–Steinberg, because the alternative on a panel with sixteen greys
    /// is banding, and a band across a photograph is far more obvious than the
    /// grain this leaves. Fewer than two levels is treated as two: one grey is
    /// not a picture.
    ///
    /// Only the grey plane is dithered. The colour plane, when there is one,
    /// is quantised by the panel controller against its own colour filter,
    /// and a picture dithered for sixteen greys and then drawn through that
    /// filter would carry the grain twice.
    pub fn dither(&mut self, levels: u8) {
        let levels = u32::from(levels.max(2));
        let width = self.width as usize;
        let height = self.height as usize;
        if width == 0 || height == 0 {
            return;
        }
        // Carried beside the pixels rather than inside them. Rounding the
        // error back into a byte at every step is what makes naive error
        // diffusion drift dark.
        let mut current_error = vec![0_i32; width];
        let mut next_error = vec![0_i32; width];
        for y in 0..height {
            for x in 0..width {
                let index = y * width + x;
                let wanted = i32::from(self.grey[index]) + current_error[x];
                let quantized = nearest_level(wanted, levels);
                self.grey[index] = u8::try_from(quantized.clamp(0, 255)).unwrap_or(255);
                let residue = wanted - quantized;
                if residue == 0 {
                    continue;
                }
                if x + 1 < width {
                    current_error[x + 1] += residue * 7 / 16;
                }
                if y + 1 < height {
                    if x > 0 {
                        next_error[x - 1] += residue * 3 / 16;
                    }
                    next_error[x] += residue * 5 / 16;
                    if x + 1 < width {
                        next_error[x + 1] += residue / 16;
                    }
                }
            }
            std::mem::swap(&mut current_error, &mut next_error);
            next_error.fill(0);
        }
    }
}

/// Whether red, green, blue pixels are grey to the eye: no sampled pixel
/// strays from grey by more than JPEG's own colour noise, bar a handful.
///
/// Every fourth pixel is looked at, and a colour picture is usually answered
/// within its first few rows.
fn looks_grey(rgb: &[u8]) -> bool {
    // JPEG leaves a grey page a few levels off grey in places; a coloured
    // pixel is tens of levels off.
    const NOISE: u8 = 24;
    let samples = rgb.len() / 12;
    // A stray coloured speck or two (a stamp, a logo) does not make a page
    // worth sending in colour.
    let allowed = samples / 1000;
    let mut coloured = 0;
    for pixel in rgb.chunks_exact(3).step_by(4) {
        let (high, low) = (
            pixel[0].max(pixel[1]).max(pixel[2]),
            pixel[0].min(pixel[1]).min(pixel[2]),
        );
        if high - low > NOISE {
            coloured += 1;
            if coloured > allowed {
                return false;
            }
        }
    }
    true
}

fn div_ceil(numerator: u64, denominator: u32) -> u32 {
    let denominator = u64::from(denominator);
    u32::try_from(numerator.div_ceil(denominator)).unwrap_or(u32::MAX)
}

fn checked_pixels(width: u32, height: u32) -> Result<u64, ImageError> {
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MAX_PIXELS {
        return Err(ImageError::TooManyPixels { pixels });
    }
    Ok(pixels)
}

/// Takes `tenths` tenths of the checker part out of `plane`, in place: what
/// `(-1 2 -1) / 4` across and then down picks out, the edges repeated. Three
/// rows of the across pass are kept at a time, each made before the row it
/// comes from is changed, so the result is that of the kernel on the plane
/// as it was.
#[allow(clippy::cast_possible_truncation)]
fn take_checker(plane: &mut [i16], width: usize, height: usize, tenths: i32) {
    let across = |row: &[i16], out: &mut [i32]| {
        for x in 0..width {
            let left = i32::from(row[x.saturating_sub(1)]);
            let right = i32::from(row[(x + 1).min(width - 1)]);
            out[x] = 2 * i32::from(row[x]) - left - right;
        }
    };
    let mut above = vec![0_i32; width];
    let mut here = vec![0_i32; width];
    let mut below = vec![0_i32; width];
    across(&plane[..width], &mut here);
    above.copy_from_slice(&here);
    for y in 0..height {
        let next = (y + 1).min(height - 1);
        across(&plane[next * width..(next + 1) * width], &mut below);
        let row = &mut plane[y * width..(y + 1) * width];
        for x in 0..width {
            // Sixteen times the kernel's answer, so this is tenths / 10 of it.
            let part = 2 * here[x] - above[x] - below[x];
            row[x] = (i32::from(row[x]) - part * tenths / 160) as i16;
        }
        std::mem::swap(&mut above, &mut here);
        std::mem::swap(&mut here, &mut below);
    }
}

fn nearest_level(value: i32, levels: u32) -> i32 {
    let steps = i32::try_from(levels - 1).unwrap_or(1).max(1);
    let clamped = value.clamp(0, 255);
    let step = (clamped * steps + 127) / 255;
    (step * 255 + steps / 2) / steps
}

/// How large a picture will be, without decoding it.
///
/// Reads the header and stops. Every format here states its own dimensions in
/// the first few dozen bytes, so this costs microseconds where [`decode`] costs
/// a hundred milliseconds for a plate off a Kobo's processor -- and a layout
/// that only needs to know how much room to leave should not be paying for
/// pixels it is not going to draw yet. The reader uses it to measure an
/// illustrated book at the moment it opens and decode the plates afterwards,
/// which is the difference between a book opening at once and the panel
/// freezing for three seconds.
///
/// Orientation is applied, so a photograph the camera wrote sideways is
/// reported the way it will be drawn rather than the way it was stored.
///
/// # Errors
///
/// The same refusals as [`decode`], for the same reasons: a header claiming
/// more than [`MAX_PIXELS`] is a header worth refusing before anyone acts on
/// it.
pub fn size(bytes: &[u8]) -> Result<(u32, u32), ImageError> {
    if bytes.len() > MAX_SOURCE_BYTES {
        return Err(ImageError::TooManyBytes { bytes: bytes.len() });
    }
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| ImageError::Undecodable(error.to_string()))?;
    if reader.format().is_none() {
        return Err(ImageError::UnknownFormat);
    }
    let mut decoder = reader
        .into_decoder()
        .map_err(|error| ImageError::Undecodable(error.to_string()))?;
    let orientation = decoder
        .orientation()
        .map_err(|error| ImageError::Undecodable(error.to_string()))?;
    let (width, height) = decoder.dimensions();
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MAX_PIXELS {
        return Err(ImageError::TooManyPixels { pixels });
    }
    // A quarter turn swaps the two. Everything else -- the flips, and no
    // orientation at all -- leaves them as they were stored.
    Ok(match orientation {
        Orientation::Rotate90
        | Orientation::Rotate270
        | Orientation::Rotate90FlipH
        | Orientation::Rotate270FlipH => (height, width),
        _ => (width, height),
    })
}

/// What [`Picture::fit`] will make of a picture `source` pixels across.
///
/// Answered from dimensions alone, so a caller holding nothing but the reply
/// from [`size`] can work out how much room the picture will take before
/// deciding to decode it. That is what lets an illustrated book be measured
/// the moment it opens and drawn a plate at a time afterwards, with no page
/// changing size when the pixels arrive.
///
/// Not the same answer as [`Picture::size_within`], which scales a small
/// picture up to its box. `fit` deliberately leaves one alone, so this does
/// too: this predicts `fit`, and a prediction that disagreed with the thing it
/// predicts would be worse than none.
#[must_use]
pub fn fitted_size(source: (u32, u32), width: u32, height: u32) -> (u32, u32) {
    let (source_width, source_height) = source;
    if source_width == 0 || source_height == 0 || width == 0 || height == 0 {
        return (0, 0);
    }
    // A picture already inside the box is left alone, the way `fit` leaves it.
    if source_width <= width && source_height <= height {
        return source;
    }
    let by_width = u64::from(width) * u64::from(source_height);
    let by_height = u64::from(height) * u64::from(source_width);
    if by_width <= by_height {
        let scaled = by_width / u64::from(source_width);
        (width, u32::try_from(scaled).unwrap_or(height).max(1))
    } else {
        let scaled = by_height / u64::from(source_height);
        (u32::try_from(scaled).unwrap_or(width).max(1), height)
    }
}

/// Keep the RGB plane only when the target display can use it.
///
/// # Errors
/// Returns the decoder's format, size or pixel-limit error.
pub fn decode_for_panel(bytes: &[u8], colour: bool) -> Result<Picture, ImageError> {
    if colour {
        decode_colour(bytes)
    } else {
        decode(bytes)
    }
}

/// Reads a picture that arrived over the network.
///
/// # Errors
///
/// Refuses anything over [`MAX_SOURCE_BYTES`] before looking at it, anything
/// claiming more than [`MAX_PIXELS`] before allocating for it, and reports
/// whatever the decoder said otherwise.
pub fn decode(bytes: &[u8]) -> Result<Picture, ImageError> {
    decode_grey(bytes, false)
}

/// A reader may discard a page's dark background. Give near-white artwork
/// a contrasting backing only if its silhouette would disappear on paper.
///
/// # Errors
/// Applies the same input and pixel limits as [`decode_for_panel`].
pub fn decode_for_reader(bytes: &[u8], colour: bool) -> Result<Picture, ImageError> {
    if colour {
        decode_rgb(bytes, true)
    } else {
        decode_grey(bytes, true)
    }
}

fn backing(luma: &image::GrayAlphaImage, reader: bool) -> u32 {
    if !reader {
        return 255;
    }
    let mut transparent = false;
    let mut ink = false;
    for p in luma.pixels() {
        if p[1] < 16 {
            transparent = true;
        }
        if p[1] >= 64 {
            if p[0] < 232 {
                return 255;
            }
            ink = true;
        }
    }
    if transparent && ink {
        32
    } else {
        255
    }
}

fn decode_grey(bytes: &[u8], contrast: bool) -> Result<Picture, ImageError> {
    if bytes.len() > MAX_SOURCE_BYTES {
        return Err(ImageError::TooManyBytes { bytes: bytes.len() });
    }
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| ImageError::Undecodable(error.to_string()))?;
    if reader.format().is_none() {
        return Err(ImageError::UnknownFormat);
    }
    // Asked before decoding, not after. This is the check that stops a header
    // claiming a billion pixels from becoming a billion pixel allocation.
    let (width, height) = reader
        .into_dimensions()
        .map_err(|error| ImageError::Undecodable(error.to_string()))?;
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MAX_PIXELS {
        return Err(ImageError::TooManyPixels { pixels });
    }
    let mut decoder = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| ImageError::Undecodable(error.to_string()))?
        .into_decoder()
        .map_err(|error| ImageError::Undecodable(error.to_string()))?;
    let orientation = decoder
        .orientation()
        .map_err(|error| ImageError::Undecodable(error.to_string()))?;
    let mut image = DynamicImage::from_decoder(decoder)
        .map_err(|error| ImageError::Undecodable(error.to_string()))?;
    image.apply_orientation(orientation);

    // Transparency is composited onto the same white paper the renderer
    // clears to. Discarding alpha first turns a transparent black logo into a
    // black rectangle. Luminance uses perceptual channel weights rather than
    // an average, which keeps coloured title lettering distinguishable once
    // the panel has no colour left to show.
    //
    // Reduced to luminance before compositing rather than after, which is the
    // same number (luminance is an affine combination whose weights sum to
    // one, so compositing commutes with it) at half the peak memory. A source
    // at `MAX_PIXELS` is twenty-five megabytes as RGBA and twelve as grey with
    // alpha, on a device with no swap.
    if !image.color().has_alpha() {
        // Nothing to composite: the grey is the luminance as decoded.
        let grey = image.into_luma8();
        return Picture::from_grey(grey.width(), grey.height(), grey.into_raw());
    }
    let luma = image.to_luma_alpha8();
    let paper = backing(&luma, contrast);
    let mut grey = Vec::with_capacity(luma.width() as usize * luma.height() as usize);
    for pixel in luma.pixels() {
        let alpha = u32::from(pixel[1]);
        let on_paper = (u32::from(pixel[0]) * alpha + paper * (255 - alpha) + 127) / 255;
        grey.push(u8::try_from(on_paper).unwrap_or(255));
    }
    Picture::from_grey(luma.width(), luma.height(), grey)
}

/// Reads a picture that arrived over the network, keeping its colour.
///
/// The same refusals and the same grey as [`decode`]: the grey plane of the
/// result is byte for byte what [`decode`] would have produced, so a caller
/// that switches between the two on the panel's say-so draws the same picture
/// on a greyscale reader either way. Transparency is composited onto white
/// per channel before anything else, for the reason given in [`decode`].
///
/// Costs more memory than [`decode`] at its peak, four bytes a pixel rather
/// than two, which is why it is a separate function and not a flag: a reader
/// without a colour panel has no reason to pay it.
///
/// # Errors
///
/// As for [`decode`].
pub fn decode_colour(bytes: &[u8]) -> Result<Picture, ImageError> {
    decode_rgb(bytes, false)
}

fn decode_rgb(bytes: &[u8], contrast: bool) -> Result<Picture, ImageError> {
    if bytes.len() > MAX_SOURCE_BYTES {
        return Err(ImageError::TooManyBytes { bytes: bytes.len() });
    }
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| ImageError::Undecodable(error.to_string()))?;
    if reader.format().is_none() {
        return Err(ImageError::UnknownFormat);
    }
    let (width, height) = reader
        .into_dimensions()
        .map_err(|error| ImageError::Undecodable(error.to_string()))?;
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MAX_PIXELS {
        return Err(ImageError::TooManyPixels { pixels });
    }
    let mut decoder = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| ImageError::Undecodable(error.to_string()))?
        .into_decoder()
        .map_err(|error| ImageError::Undecodable(error.to_string()))?;
    let orientation = decoder
        .orientation()
        .map_err(|error| ImageError::Undecodable(error.to_string()))?;
    let mut image = DynamicImage::from_decoder(decoder)
        .map_err(|error| ImageError::Undecodable(error.to_string()))?;
    image.apply_orientation(orientation);

    if !image.color().has_alpha() {
        if !image.color().has_color() {
            // A grey page, as most manga are: there is no colour to keep, and
            // carrying three copies of every pixel through the resize would
            // cost three times as much for the same picture.
            let grey = image.into_luma8();
            return Picture::from_grey(grey.width(), grey.height(), grey.into_raw());
        }
        // A JPEG, or a PNG without transparency: nothing to composite, so the
        // two planes come straight from the decode, with no RGBA copy.
        let picture =
            Picture::from_rgb(image.width(), image.height(), image.into_rgb8().into_raw())?;
        // Most manga is grey art saved as a colour JPEG. Carried as colour it
        // is three times the bytes to resize and to hand to the panel, which
        // then draws it in grey anyway: on a comic page that was most of the
        // wait between a tap and the page changing.
        return Ok(if picture.colour().is_some_and(looks_grey) {
            picture.into_grey_picture()
        } else {
            picture
        });
    }
    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
    let mut grey = Vec::with_capacity(width as usize * height as usize);
    // Luminance first, exactly as `decode` computes it, then each channel
    // composited onto white, so the grey plane matches `decode` and the
    // colour plane matches what the grey was taken from.
    let luma = image.to_luma_alpha8();
    let paper = backing(&luma, contrast);
    for (pixel, luma) in rgba.pixels().zip(luma.pixels()) {
        let alpha = u32::from(pixel[3]);
        let on_paper = |value: u8| {
            u8::try_from((u32::from(value) * alpha + paper * (255 - alpha) + 127) / 255)
                .unwrap_or(255)
        };
        rgb.extend_from_slice(&[on_paper(pixel[0]), on_paper(pixel[1]), on_paper(pixel[2])]);
        grey.push(on_paper(luma[0]));
    }
    let mut picture = Picture::from_grey(width, height, grey)?;
    picture.colour = Some(rgb);
    Ok(picture)
}

#[cfg(test)]
mod tests {
    use super::{
        decode, decode_colour, encode_png_rgb, fitted_size, size, FitMode, ImageError, Picture,
        MAX_ENLARGEMENT, MAX_PIXELS, PANEL_GREYS,
    };
    use image::{DynamicImage, ImageFormat, RgbImage, RgbaImage};
    use std::io::Cursor;

    /// A real four by four JPEG, so the decoder is exercised against a file
    /// rather than against a mock of one.
    fn tiny_jpeg() -> Vec<u8> {
        const BASE64: &str = concat!(
            "/9j/4AAQSkZJRgABAQEAYABgAAD/2wBDAAgGBgcGBQgHBwcJCQgKDBQNDAsLDBkSEw8UHRofHh0a",
            "HBwgJC4nICIsIxwcKDcpLDAxNDQ0Hyc5PTgyPC4zNDL/wAALCAAEAAQBAREA/8QAHwAAAQUBAQEB",
            "AQEAAAAAAAAAAAECAwQFBgcICQoL/8QAtRAAAgEDAwIEAwUFBAQAAAF9AQIDAAQRBRIhMUEGE1Fh",
            "ByJxFDKBkaEII0KxwRVS0fAkM2JyggkKFhcYGRolJicoKSo0NTY3ODk6Q0RFRkdISUpTVFVWV1hZ",
            "WmNkZWZnaGlqc3R1dnd4eXqDhIWGh4iJipKTlJWWl5iZmqKjpKWmp6ipqrKztLW2t7i5usLDxMXG",
            "x8jJytLT1NXW19jZ2uHi4+Tl5ufo6erx8vP09fb3+Pn6/9oACAEBAAA/APn+v//Z"
        );
        decode_base64(BASE64)
    }

    fn decode_base64(text: &str) -> Vec<u8> {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = Vec::new();
        let mut accumulator = 0_u32;
        let mut bits = 0_u32;
        for byte in text.bytes() {
            if byte == b'=' {
                break;
            }
            let Some(value) = ALPHABET.iter().position(|candidate| *candidate == byte) else {
                continue;
            };
            accumulator = (accumulator << 6) | u32::try_from(value).unwrap_or(0);
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push(u8::try_from((accumulator >> bits) & 0xff).unwrap_or(0));
            }
        }
        out
    }

    fn png(width: u32, height: u32, rgba: Vec<u8>) -> Vec<u8> {
        let image = RgbaImage::from_raw(width, height, rgba).expect("rgba fixture");
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(image)
            .write_to(&mut bytes, ImageFormat::Png)
            .expect("encode png");
        bytes.into_inner()
    }

    fn oriented_jpeg() -> Vec<u8> {
        let image = RgbImage::from_raw(2, 1, vec![255, 0, 0, 0, 0, 0]).expect("rgb fixture");
        let mut encoded = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(image)
            .write_to(&mut encoded, ImageFormat::Jpeg)
            .expect("encode jpeg");
        let jpeg = encoded.into_inner();

        // Minimal little-endian Exif IFD carrying orientation 6 (rotate 90°).
        let exif: [u8; 36] = [
            0xff, 0xe1, 0x00, 0x22, b'E', b'x', b'i', b'f', 0, 0, b'I', b'I', 0x2a, 0, 8, 0, 0, 0,
            1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0,
        ];
        let mut result = Vec::with_capacity(jpeg.len() + exif.len());
        result.extend_from_slice(&jpeg[..2]);
        result.extend_from_slice(&exif);
        result.extend_from_slice(&jpeg[2..]);
        result
    }

    #[test]
    fn a_real_jpeg_decodes_to_grey_bytes() {
        let picture = decode(&tiny_jpeg()).expect("decode the jpeg");
        assert_eq!(picture.width(), 4);
        assert_eq!(picture.height(), 4);
        assert_eq!(picture.grey().len(), 16);
    }

    #[test]
    fn reader_preserves_white_marks_on_a_transparent_background() {
        let mark = png(2, 1, vec![0, 0, 0, 0, 255, 255, 255, 255]);
        assert_eq!(decode(&mark).unwrap().grey(), &[255, 255]);
        for colour in [false, true] {
            let picture = super::decode_for_reader(&mark, colour).unwrap();
            assert_eq!(picture.grey(), &[32, 255]);
            let plain = png(2, 1, vec![0, 0, 0, 0, 80, 80, 80, 255]);
            assert_eq!(
                super::decode_for_reader(&plain, colour).unwrap().grey(),
                decode(&plain).unwrap().grey()
            );
        }
    }

    #[test]
    fn transparent_pixels_are_composited_onto_paper() {
        let picture = decode(&png(2, 1, vec![0, 0, 0, 0, 0, 0, 0, 255])).expect("png");
        assert_eq!(picture.grey(), &[255, 0]);
    }

    #[test]
    fn colour_is_reduced_by_perceptual_weight_rather_than_by_average() {
        // An averaged red and an averaged blue come out the same grey, which
        // on a book cover is the title disappearing into its background.
        let picture = decode(&png(
            3,
            1,
            vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255],
        ))
        .expect("png");
        let [red, green, blue] = <[u8; 3]>::try_from(picture.grey()).expect("three pixels");
        assert!(green > red && red > blue, "{red} {green} {blue}");
    }

    #[test]
    fn a_half_transparent_pixel_lands_between_its_colour_and_the_paper() {
        let opaque = decode(&png(1, 1, vec![0, 0, 0, 255])).expect("png");
        let half = decode(&png(1, 1, vec![0, 0, 0, 128])).expect("png");
        assert_eq!(opaque.grey(), &[0]);
        assert_eq!(half.grey(), &[127]);
    }

    #[test]
    fn decoding_in_colour_keeps_the_colour_and_the_very_same_grey() {
        let bytes = png(3, 1, vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 128]);
        let grey = decode(&bytes).expect("grey");
        let colour = decode_colour(&bytes).expect("colour");
        assert_eq!(colour.grey(), grey.grey(), "the two decoders must agree");
        assert!(grey.colour().is_none());
        // Opaque red and green survive; the half-transparent blue is laid on
        // white per channel, so it comes out a pale blue and not a dark one.
        assert_eq!(
            colour.colour(),
            Some(&[255, 0, 0, 0, 255, 0, 127, 127, 255][..])
        );
        assert_eq!(colour.width(), 3);

        // A grey JPEG has no colour to keep, so none is carried; a colour one does.
        let jpeg = decode_colour(&tiny_jpeg()).expect("jpeg");
        assert!(jpeg.colour().is_none());
        assert_eq!(jpeg.grey(), decode(&tiny_jpeg()).expect("grey").grey());
        let mut tinted = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut tinted)
            .encode_image(&RgbImage::from_pixel(4, 4, image::Rgb([200, 40, 40])))
            .expect("encode");
        let tinted_in_colour = decode_colour(&tinted).expect("tinted");
        assert_eq!(tinted_in_colour.colour().map(<[u8]>::len), Some(4 * 4 * 3));
        assert_eq!(
            tinted_in_colour.grey(),
            decode(&tinted).expect("grey").grey()
        );
    }

    /// A tone in diagonal stripes three pixels apart, the pitch of the
    /// colour filter, beside strokes that run straight down.
    fn tone_and_strokes() -> (usize, usize, Vec<u8>) {
        let (width, height) = (96, 40);
        let grey = (0..width * height)
            .map(|i| {
                let (x, y) = (i % width, i / width);
                if x < 32 {
                    if (x + y) % 3 == 0 {
                        0
                    } else {
                        255
                    }
                } else if x >= 60 && x % 10 < 3 {
                    0
                } else {
                    255
                }
            })
            .collect();
        (width, height, grey)
    }

    #[test]
    fn softening_flattens_a_tone_at_the_filters_pitch() {
        let (width, _height, grey) = tone_and_strokes();
        let mut picture = Picture::from_grey(96, 40, grey.clone()).expect("grey");
        picture.soften();
        // Away from the edges of the picture and of the tone.
        let (mut low, mut high) = (255, 0);
        for y in 5..35 {
            for x in 5..27 {
                let value = picture.grey()[y * width + x];
                low = low.min(value);
                high = high.max(value);
            }
        }
        assert!(high - low <= 40, "the tone is all but flat: {low}..{high}");
    }

    #[test]
    fn softening_leaves_strokes_and_edges_that_run_straight_untouched() {
        let (width, height, grey) = tone_and_strokes();
        let mut picture = Picture::from_grey(96, 40, grey.clone()).expect("grey");
        picture.soften();
        for y in 0..height {
            for x in 36..width {
                let at = y * width + x;
                assert_eq!(picture.grey()[at], grey[at], "the stroke at {x},{y}");
            }
        }
        // Lines one pixel apart across the page, the finest there are, also
        // stay: they do not beat against a filter that runs diagonally.
        let lines: Vec<u8> = (0..16 * 16)
            .map(|i| if (i / 16) % 2 == 0 { 0 } else { 255 })
            .collect();
        let mut picture = Picture::from_grey(16, 16, lines.clone()).expect("grey");
        picture.soften();
        assert_eq!(picture.grey(), &lines[..]);
    }

    #[test]
    fn a_grey_page_saved_in_colour_comes_back_grey_and_a_coloured_one_stays_colour() {
        let encode = |picture: RgbImage| {
            let mut bytes = Vec::new();
            image::codecs::jpeg::JpegEncoder::new(&mut bytes)
                .encode_image(&picture)
                .expect("encode");
            bytes
        };
        let grey = RgbImage::from_fn(64, 64, |x, y| {
            let v = u8::try_from((x * 4 + y) % 256).unwrap_or(0);
            image::Rgb([v, v.saturating_add(3), v])
        });
        assert!(decode_colour(&encode(grey))
            .expect("grey")
            .colour()
            .is_none());
        let red = RgbImage::from_pixel(64, 64, image::Rgb([200, 30, 30]));
        assert!(decode_colour(&encode(red)).expect("red").colour().is_some());
    }

    #[test]
    fn a_colour_picture_scales_both_planes_together_and_can_drop_one() {
        let mut rgb = Vec::new();
        for _ in 0..8 * 8 {
            rgb.extend_from_slice(&[200, 40, 40]);
        }
        let picture = Picture::from_rgb(8, 8, rgb).expect("sized");
        assert!(Picture::from_rgb(8, 8, vec![0; 64]).is_err());
        let fitted = picture.fit(4, 4).expect("fit");
        assert_eq!((fitted.width(), fitted.height()), (4, 4));
        assert_eq!(fitted.grey().len(), 16);
        let colour = fitted.colour().expect("kept");
        assert_eq!(colour.len(), 48);
        // A flat colour resamples to itself.
        assert!(colour.chunks_exact(3).all(|c| c == [200, 40, 40]));
        let covered = picture.cover(2, 4).expect("cover");
        assert_eq!(covered.colour().map(<[u8]>::len), Some(2 * 4 * 3));
        let grey_only = fitted.clone().into_grey_picture();
        assert!(grey_only.colour().is_none());
        assert_eq!(grey_only.grey(), fitted.grey());
        assert_eq!(fitted.into_colour().map(|c| c.len()), Some(48));

        let png = encode_png_rgb(1, 1, &[200, 40, 10]).expect("png");
        let back = decode_colour(&png).expect("round trip");
        assert_eq!(back.colour(), Some(&[200, 40, 10][..]));
        // Near enough grey that the panel would draw it in grey: kept grey.
        let near = encode_png_rgb(1, 1, &[1, 2, 3]).expect("png");
        assert!(decode_colour(&near).expect("near grey").colour().is_none());
        assert!(encode_png_rgb(1, 1, &[1, 2]).is_err());
    }

    #[test]
    fn jpeg_exif_orientation_is_applied_before_layout() {
        let picture = decode(&oriented_jpeg()).expect("oriented jpeg");
        assert_eq!((picture.width(), picture.height()), (1, 2));
    }

    #[test]
    fn something_that_is_not_a_picture_is_refused_rather_than_guessed_at() {
        let error = decode(b"<!doctype html><title>not a picture</title>").expect_err("refused");
        assert!(matches!(
            error,
            ImageError::UnknownFormat | ImageError::Undecodable(_)
        ));
    }

    /// The decoder reads bytes from a stranger, so the ceiling has to hold
    /// before anything is allocated rather than after.
    #[test]
    fn an_enormous_claim_is_refused_before_it_is_believed() {
        let error = Picture::from_grey(100_000, 100_000, Vec::new()).expect_err("refused");
        assert!(matches!(error, ImageError::TooManyPixels { .. }));
        assert!(u64::from(100_000_u32) * u64::from(100_000_u32) > MAX_PIXELS);
    }

    #[test]
    fn grey_bytes_that_are_not_the_size_they_claim_are_refused() {
        let error = Picture::from_grey(4, 4, vec![0; 15]).expect_err("refused");
        assert!(matches!(error, ImageError::Undecodable(_)));
    }

    #[test]
    fn fitting_keeps_the_shape_of_the_picture() {
        // A book cover: taller than it is wide, which is the case a square box
        // gets wrong if it scales both axes independently.
        let picture = Picture::from_grey(190, 300, vec![128; 190 * 300]).expect("build");
        let fitted = picture.fit(120, 120).expect("fit");
        assert_eq!(fitted.height(), 120, "the tall edge is the one that binds");
        assert_eq!(fitted.width(), 76, "190/300 of 120, kept exactly");
        assert_eq!(fitted.grey().len(), 76 * 120);
    }

    #[test]
    fn cover_fills_the_box_and_crops_from_the_centre() {
        let picture =
            Picture::from_grey(4, 2, vec![10, 20, 30, 40, 10, 20, 30, 40]).expect("build");
        let covered = picture.prepare(2, 2, FitMode::Cover).expect("cover");
        assert_eq!((covered.width(), covered.height()), (2, 2));
        assert_eq!(covered.grey(), &[20, 30, 20, 30]);
    }

    #[test]
    fn resize_targets_are_bounded_before_allocation() {
        let picture = Picture::from_grey(1, 1, vec![0]).expect("build");
        assert!(matches!(
            picture.cover(u32::MAX, u32::MAX),
            Err(ImageError::TooManyPixels { .. })
        ));
    }

    #[test]
    fn a_picture_smaller_than_its_box_is_left_alone() {
        let picture = Picture::from_grey(20, 30, vec![7; 600]).expect("build");
        let fitted = picture.fit(400, 400).expect("fit");
        assert_eq!((fitted.width(), fitted.height()), (20, 30));
        assert_eq!(fitted.grey(), picture.grey(), "and not resampled either");
    }

    /// The defect this exists for: a Gutenberg cover is 190 by 300, a portrait
    /// tile on the Clara is more than twice that, and `fit` left the cover at
    /// its published size floating in an empty cell.
    #[test]
    fn a_cover_given_a_tile_of_its_own_is_enlarged_to_most_of_it() {
        let picture = Picture::from_grey(190, 300, vec![128; 190 * 300]).expect("build");
        let filled = picture.fit_enlarging(480, 660).expect("fit");
        assert_eq!(filled.height(), 660, "the tall edge is the one that binds");
        assert_eq!(filled.width(), 418, "190/300 of 660, kept exactly");
        assert_eq!(filled.grey().len(), 418 * 660);
    }

    #[test]
    fn enlargement_stops_before_a_picture_becomes_a_blur() {
        let picture = Picture::from_grey(40, 40, vec![9; 1600]).expect("build");
        let filled = picture.fit_enlarging(4000, 4000).expect("fit");
        assert_eq!(
            (filled.width(), filled.height()),
            (40 * MAX_ENLARGEMENT, 40 * MAX_ENLARGEMENT),
            "the cap decides, not the box"
        );
    }

    #[test]
    fn enlarging_still_never_overflows_a_box_a_picture_already_exceeds() {
        let picture = Picture::from_grey(1000, 1000, vec![9; 1_000_000]).expect("build");
        let filled = picture.fit_enlarging(100, 100).expect("fit");
        assert_eq!((filled.width(), filled.height()), (100, 100));
    }

    /// The whole point of reading a header: the answer has to be the same one
    /// decoding would have given, or a page measured from it moves when the
    /// pixels turn up -- which is the thing this was written to stop.
    #[test]
    fn the_size_read_from_a_header_is_the_size_the_decoder_returns() {
        let jpeg = tiny_jpeg();
        let decoded = decode(&jpeg).expect("decode");
        assert_eq!(
            size(&jpeg).expect("header"),
            (decoded.width(), decoded.height())
        );

        let png = png(37, 91, vec![200; 37 * 91 * 4]);
        let decoded = decode(&png).expect("decode");
        assert_eq!(
            size(&png).expect("header"),
            (decoded.width(), decoded.height())
        );
    }

    /// And the same for the size it will be drawn at, which is what a layout
    /// actually reserves room for.
    #[test]
    fn a_predicted_fit_is_the_fit_that_happens() {
        for (width, height) in [(37, 91), (400, 200), (16, 16)] {
            let picture = Picture::from_grey(width, height, vec![64; (width * height) as usize])
                .expect("build");
            for (box_width, box_height) in [(100, 100), (945, 1063), (10, 4000)] {
                let fitted = picture.fit(box_width, box_height).expect("fit");
                assert_eq!(
                    fitted_size((width, height), box_width, box_height),
                    (fitted.width(), fitted.height()),
                    "a {width} by {height} picture in a {box_width} by {box_height} box"
                );
            }
        }
    }

    #[test]
    fn a_box_with_no_area_is_refused_rather_than_producing_nothing() {
        let picture = Picture::from_grey(4, 4, vec![0; 16]).expect("build");
        assert_eq!(
            picture.fit(0, 10).expect_err("refused"),
            ImageError::EmptyBox
        );
    }

    #[test]
    fn dithering_leaves_only_the_greys_the_panel_can_hold() {
        // A gradient, which is exactly what bands when it is simply rounded.
        let grey = (0..=255_u8).collect::<Vec<_>>();
        let mut picture = Picture::from_grey(16, 16, grey).expect("build");
        picture.dither(PANEL_GREYS);
        let allowed = (0..u32::from(PANEL_GREYS))
            .map(|step| u8::try_from((step * 255 + 7) / 15).unwrap_or(255))
            .collect::<Vec<_>>();
        for value in picture.grey() {
            assert!(
                allowed.contains(value),
                "{value} is not one of the {PANEL_GREYS} greys: {allowed:?}"
            );
        }
    }

    /// Error diffusion that rounds inside the pixel buffer drifts, and a
    /// photograph that comes out visibly darker than it went in is the usual
    /// symptom. The mean has to survive the reduction.
    #[test]
    fn dithering_keeps_the_overall_brightness() {
        let grey = (0..1024)
            .map(|index| u8::try_from(index % 256).unwrap_or(0))
            .collect::<Vec<_>>();
        let picture = Picture::from_grey(32, 32, grey).expect("build");
        let before = average(picture.grey());
        let mut dithered = picture.clone();
        dithered.dither(PANEL_GREYS);
        let after = average(dithered.grey());
        assert!(
            (before - after).abs() < 3.0,
            "brightness moved from {before} to {after}"
        );
    }

    #[test]
    fn one_grey_is_not_a_picture_so_the_floor_is_two() {
        let mut picture = Picture::from_grey(4, 4, vec![90; 16]).expect("build");
        picture.dither(0);
        for value in picture.grey() {
            assert!(
                *value == 0 || *value == 255,
                "{value} is not black or white"
            );
        }
    }

    fn average(values: &[u8]) -> f64 {
        let count = u32::try_from(values.len()).expect("a short fixture");
        values.iter().map(|value| f64::from(*value)).sum::<f64>() / f64::from(count)
    }
}
