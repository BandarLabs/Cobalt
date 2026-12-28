//! Reversible framebuffer region access.
//!
//! Regions are read and written with positional file I/O rather than a memory
//! mapping, so no unsafe code is required and every access is bounds checked
//! against both the visible screen and the reported framebuffer length.
//!
//! Reading is always available. Writing pixels requires the non-default
//! `device-write` feature, so a default build has no callable pixel-write path.

use crate::refresh::Rect;
use kobo_profile::{Bitfield, DeviceProfile};
use std::fs::File;
use std::io;
#[cfg(unix)]
use std::os::unix::fs::FileExt as _;
#[cfg(feature = "device-write")]
use std::time::{Duration, Instant};

/// Positional reads. `read_exact_at` is Unix-only in `std`; the Windows
/// `seek_read` answers the same question through the same cursor-less handle.
#[cfg(unix)]
fn read_exact_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<()> {
    file.read_exact_at(buffer, offset)
}

#[cfg(windows)]
fn read_exact_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt as _;
    let mut filled = 0;
    while filled < buffer.len() {
        let read = file.seek_read(&mut buffer[filled..], offset + filled as u64)?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "positional framebuffer read ended early",
            ));
        }
        filled += read;
    }
    Ok(())
}

/// Positional writes, behind the same reasoning as [`read_exact_at`].
#[cfg(all(unix, feature = "device-write"))]
fn write_all_at(file: &File, buffer: &[u8], offset: u64) -> io::Result<()> {
    file.write_all_at(buffer, offset)
}

#[cfg(all(windows, feature = "device-write"))]
fn write_all_at(file: &File, buffer: &[u8], offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt as _;
    let mut written = 0;
    while written < buffer.len() {
        let done = file.seek_write(&buffer[written..], offset + written as u64)?;
        if done == 0 {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "positional framebuffer write accepted no bytes",
            ));
        }
        written += done;
    }
    Ok(())
}

/// Bytes per pixel required by every supported Kobo surface.
pub const SUPPORTED_BYTES_PER_PIXEL: usize = 4;

/// Byte index of the alpha channel inside a supported pixel.
///
/// The verified Clara BW surface reports red/green/blue/alpha at bit offsets
/// 0/8/16/24, which on this little-endian device places alpha in the last byte.
pub const ALPHA_BYTE_INDEX: usize = 3;

/// Which byte of a supported pixel holds each colour channel.
///
/// A greyscale write never needs this: it puts the same value in every
/// non-alpha byte and the order cannot matter. A colour write does, and the
/// answer comes from the framebuffer's reported bitfields rather than an
/// assumption. The two controller families disagree: the `MediaTek` panels
/// report red at bit 0 and the i.MX6 panels report blue there.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ChannelOrder {
    red: usize,
    green: usize,
    blue: usize,
}

impl ChannelOrder {
    /// Resolves the byte of each channel from the framebuffer's bitfields.
    ///
    /// `None` when any channel is not a whole byte inside the four, or two
    /// channels share one, or one of them sits where alpha does. Every
    /// supported profile resolves; the check is there for the snapshot a
    /// future device reports.
    #[must_use]
    pub fn from_bitfields(red: Bitfield, green: Bitfield, blue: Bitfield) -> Option<Self> {
        let byte = |field: Bitfield| {
            (field.length == 8 && field.offset % 8 == 0 && field.msb_right == 0)
                .then_some(field.offset as usize / 8)
                .filter(|index| *index < SUPPORTED_BYTES_PER_PIXEL && *index != ALPHA_BYTE_INDEX)
        };
        let (red, green, blue) = (byte(red)?, byte(green)?, byte(blue)?);
        (red != green && green != blue && red != blue).then_some(Self { red, green, blue })
    }

    /// The order a profile's framebuffer facts describe.
    #[must_use]
    pub fn from_profile(profile: &DeviceProfile) -> Option<Self> {
        Self::from_bitfields(profile.red, profile.green, profile.blue)
    }

    /// Writes one colour into the four bytes of a pixel, opaque.
    fn store(self, pixel: &mut [u8], [red, green, blue]: [u8; 3]) {
        pixel[self.red] = red;
        pixel[self.green] = green;
        pixel[self.blue] = blue;
        pixel[ALPHA_BYTE_INDEX] = u8::MAX;
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SurfaceGeometry {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub bits_per_pixel: u32,
    pub memory_length: u64,
}

#[derive(Debug)]
pub enum SurfaceError {
    UnsupportedPixelFormat,
    InconsistentGeometry,
    RegionOutsideScreen,
    RegionOutsideMemory,
    RegionMismatch,
    Io(io::Error),
}

impl std::fmt::Display for SurfaceError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedPixelFormat => {
                formatter.write_str("surface is not 32-bit four-byte pixels")
            }
            Self::InconsistentGeometry => {
                formatter.write_str("surface stride or length is inconsistent with its resolution")
            }
            Self::RegionOutsideScreen => formatter.write_str("region falls outside the screen"),
            Self::RegionOutsideMemory => {
                formatter.write_str("region falls outside the mapped framebuffer length")
            }
            Self::RegionMismatch => {
                formatter.write_str("snapshot does not describe the requested region")
            }
            Self::Io(error) => write!(formatter, "framebuffer io: {error}"),
        }
    }
}

impl std::error::Error for SurfaceError {}

impl From<io::Error> for SurfaceError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// A validated placement of one region inside one surface.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RegionPlacement {
    region: Rect,
    row_bytes: usize,
    first_row_offset: u64,
    stride: u64,
}

impl RegionPlacement {
    /// Validates `region` against `geometry`.
    ///
    /// # Errors
    ///
    /// Returns an error when the pixel format is unsupported, the geometry is
    /// self-inconsistent, or the region leaves the screen or the framebuffer.
    pub fn new(geometry: SurfaceGeometry, region: Rect) -> Result<Self, SurfaceError> {
        let bytes_per_pixel = usize::try_from(geometry.bits_per_pixel)
            .ok()
            .filter(|bits| *bits == SUPPORTED_BYTES_PER_PIXEL * 8)
            .map(|_| SUPPORTED_BYTES_PER_PIXEL)
            .ok_or(SurfaceError::UnsupportedPixelFormat)?;

        let stride = u64::from(geometry.stride);
        let visible_row_bytes = u64::from(geometry.width)
            .checked_mul(bytes_per_pixel as u64)
            .ok_or(SurfaceError::InconsistentGeometry)?;
        let required_length = stride
            .checked_mul(u64::from(geometry.height))
            .ok_or(SurfaceError::InconsistentGeometry)?;
        if geometry.width == 0
            || geometry.height == 0
            || stride < visible_row_bytes
            || geometry.memory_length < required_length
        {
            return Err(SurfaceError::InconsistentGeometry);
        }

        if region.width == 0 || region.height == 0 {
            return Err(SurfaceError::RegionOutsideScreen);
        }
        let right = region
            .x
            .checked_add(region.width)
            .ok_or(SurfaceError::RegionOutsideScreen)?;
        let bottom = region
            .y
            .checked_add(region.height)
            .ok_or(SurfaceError::RegionOutsideScreen)?;
        if right > geometry.width || bottom > geometry.height {
            return Err(SurfaceError::RegionOutsideScreen);
        }

        let row_bytes = usize::try_from(region.width)
            .ok()
            .and_then(|width| width.checked_mul(bytes_per_pixel))
            .ok_or(SurfaceError::RegionOutsideMemory)?;
        let first_row_offset = u64::from(region.y)
            .checked_mul(stride)
            .and_then(|row| {
                row.checked_add(u64::from(region.x).checked_mul(bytes_per_pixel as u64)?)
            })
            .ok_or(SurfaceError::RegionOutsideMemory)?;
        let last_row_end = u64::from(bottom - 1)
            .checked_mul(stride)
            .and_then(|row| row.checked_add(u64::from(right).checked_mul(bytes_per_pixel as u64)?))
            .ok_or(SurfaceError::RegionOutsideMemory)?;
        if last_row_end > geometry.memory_length {
            return Err(SurfaceError::RegionOutsideMemory);
        }

        Ok(Self {
            region,
            row_bytes,
            first_row_offset,
            stride,
        })
    }

    #[must_use]
    pub fn region(&self) -> Rect {
        self.region
    }

    #[must_use]
    pub fn row_bytes(&self) -> usize {
        self.row_bytes
    }

    #[must_use]
    pub fn total_bytes(&self) -> usize {
        self.row_bytes.saturating_mul(self.region.height as usize)
    }

    fn row_offset(&self, row: u32) -> Option<u64> {
        u64::from(row)
            .checked_mul(self.stride)
            .and_then(|delta| self.first_row_offset.checked_add(delta))
    }

    #[cfg_attr(not(feature = "device-write"), allow(dead_code))]
    fn is_contiguous(&self) -> bool {
        self.region.x == 0 && self.row_bytes as u64 == self.stride
    }
}

/// The exact bytes of one framebuffer region, sufficient to restore it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RegionSnapshot {
    placement: RegionPlacement,
    pixels: Vec<u8>,
}

impl RegionSnapshot {
    #[must_use]
    pub fn placement(&self) -> RegionPlacement {
        self.placement
    }

    #[must_use]
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Returns the same region with red, green, and blue inverted and alpha
    /// preserved. This is the reversible test pattern used by smoke tests.
    #[must_use]
    pub fn inverted_rgb(&self) -> Self {
        let mut pixels = self.pixels.clone();
        for (index, byte) in pixels.iter_mut().enumerate() {
            if index % SUPPORTED_BYTES_PER_PIXEL != ALPHA_BYTE_INDEX {
                *byte = !*byte;
            }
        }
        Self {
            placement: self.placement,
            pixels,
        }
    }

    /// Returns whether the two snapshots cover the same region byte for byte.
    #[must_use]
    pub fn matches(&self, other: &Self) -> bool {
        self.placement == other.placement && self.pixels == other.pixels
    }

    /// Builds a writable region from one rendered 8-bit grayscale image.
    ///
    /// This is the only way rendered pixels become framebuffer bytes, and it
    /// deliberately produces the same `RegionSnapshot` type that `capture`
    /// returns. A rendered frame is therefore constrained exactly like a
    /// captured one: it carries a validated placement, so drawing it can only
    /// ever touch the region it was built for, and a renderer that produces the
    /// wrong number of pixels is rejected here rather than writing a shifted
    /// image across the whole screen.
    ///
    /// Each grayscale value is expanded to the panel's 32-bit format with equal
    /// red, green, and blue and an opaque alpha byte.
    ///
    /// # Errors
    ///
    /// Returns an error when the region is invalid for `geometry` or `gray`
    /// does not hold exactly one byte per pixel of `region`.
    pub fn from_grayscale(
        geometry: SurfaceGeometry,
        region: Rect,
        gray: &[u8],
    ) -> Result<Self, SurfaceError> {
        let placement = RegionPlacement::new(geometry, region)?;
        let expected = (region.width as usize).saturating_mul(region.height as usize);
        if gray.len() != expected {
            return Err(SurfaceError::RegionMismatch);
        }
        let mut pixels = vec![0_u8; placement.total_bytes()];
        for (pixel, gray) in pixels
            .chunks_exact_mut(SUPPORTED_BYTES_PER_PIXEL)
            .zip(gray.iter().copied())
        {
            pixel.copy_from_slice(&grey_word(gray));
        }
        Ok(Self { placement, pixels })
    }

    /// Builds a writable region from one rendered 8-bit RGB image.
    ///
    /// The colour counterpart of [`Self::from_grayscale`], with the same
    /// guarantees: a validated placement, and a rejection when `rgb` does not
    /// hold exactly three bytes per pixel of `region`. Each channel goes to
    /// the byte `order` names, so the same rendered image lands correctly on
    /// either channel layout.
    ///
    /// # Errors
    ///
    /// Returns an error when the region is invalid for `geometry` or `rgb`
    /// does not hold exactly three bytes per pixel of `region`.
    pub fn from_rgb(
        geometry: SurfaceGeometry,
        region: Rect,
        rgb: &[u8],
        order: ChannelOrder,
    ) -> Result<Self, SurfaceError> {
        let row_bytes = (region.width as usize).saturating_mul(3);
        let expected = row_bytes.saturating_mul(region.height as usize);
        if row_bytes == 0 || rgb.len() != expected {
            return Err(SurfaceError::RegionMismatch);
        }
        Self::from_rgb_rows(geometry, region, rgb.chunks_exact(row_bytes), order)
    }

    /// Builds a writable region from RGB rows read straight out of a larger
    /// image.
    ///
    /// The same as [`Self::from_rgb`] for an image that already lives row by
    /// row inside something wider, such as a rendered frame, so the region
    /// need not be copied out into its own buffer first. Every row must hold
    /// exactly three bytes per pixel of `region.width`, and there must be
    /// exactly `region.height` of them.
    ///
    /// # Errors
    ///
    /// Returns an error when the region is invalid for `geometry`, a row is
    /// the wrong length, or the row count differs from the region's height.
    pub fn from_rgb_rows<'a>(
        geometry: SurfaceGeometry,
        region: Rect,
        rows: impl IntoIterator<Item = &'a [u8]>,
        order: ChannelOrder,
    ) -> Result<Self, SurfaceError> {
        let placement = RegionPlacement::new(geometry, region)?;
        let row_bytes = (region.width as usize).saturating_mul(3);
        let mut pixels = vec![0_u8; placement.total_bytes()];
        let mut targets = pixels.chunks_exact_mut(placement.row_bytes);
        let mut written = 0_usize;
        for source in rows {
            // A source with more rows than the region is as wrong as one
            // with fewer; neither may be quietly cropped to fit.
            let target = targets.next().ok_or(SurfaceError::RegionMismatch)?;
            if source.len() != row_bytes {
                return Err(SurfaceError::RegionMismatch);
            }
            for (pixel, colour) in target
                .chunks_exact_mut(SUPPORTED_BYTES_PER_PIXEL)
                .zip(source.chunks_exact(3))
            {
                order.store(pixel, [colour[0], colour[1], colour[2]]);
            }
            written += 1;
        }
        if written != region.height as usize {
            return Err(SurfaceError::RegionMismatch);
        }
        Ok(Self { placement, pixels })
    }
}

/// Reads the exact bytes of `region`.
///
/// # Errors
///
/// Returns an error when the region is invalid or the read fails.
pub fn read_region(
    framebuffer: &File,
    geometry: SurfaceGeometry,
    region: Rect,
) -> Result<RegionSnapshot, SurfaceError> {
    let placement = RegionPlacement::new(geometry, region)?;
    let mut pixels = vec![0_u8; placement.total_bytes()];
    for row in 0..placement.region.height {
        let offset = placement
            .row_offset(row)
            .ok_or(SurfaceError::RegionOutsideMemory)?;
        let start = (row as usize).saturating_mul(placement.row_bytes);
        let end = start.saturating_add(placement.row_bytes);
        let slice = pixels
            .get_mut(start..end)
            .ok_or(SurfaceError::RegionOutsideMemory)?;
        read_exact_at(framebuffer, slice, offset)?;
    }
    Ok(RegionSnapshot { placement, pixels })
}

/// Writes `snapshot` back to the region it came from.
///
/// The snapshot carries its own validated placement, so this cannot address any
/// region other than the one that was read.
///
/// # Errors
///
/// Returns an error when the snapshot does not describe `region` or the write
/// fails.
#[cfg(feature = "device-write")]
pub fn write_region(
    framebuffer: &File,
    geometry: SurfaceGeometry,
    snapshot: &RegionSnapshot,
) -> Result<(), SurfaceError> {
    let placement = RegionPlacement::new(geometry, snapshot.placement.region)?;
    if placement != snapshot.placement || snapshot.pixels.len() != placement.total_bytes() {
        return Err(SurfaceError::RegionMismatch);
    }
    if placement.is_contiguous() {
        write_all_at(framebuffer, &snapshot.pixels, placement.first_row_offset)?;
        return Ok(());
    }
    for row in 0..placement.region.height {
        let offset = placement
            .row_offset(row)
            .ok_or(SurfaceError::RegionOutsideMemory)?;
        let start = (row as usize).saturating_mul(placement.row_bytes);
        let end = start.saturating_add(placement.row_bytes);
        let slice = snapshot
            .pixels
            .get(start..end)
            .ok_or(SurfaceError::RegionOutsideMemory)?;
        write_all_at(framebuffer, slice, offset)?;
    }
    Ok(())
}

/// A grey pixel in the panel's 32-bit format, as one word rather than four
/// bytes so the compiler can write several at once.
#[inline]
fn grey_word(grey: u8) -> [u8; SUPPORTED_BYTES_PER_PIXEL] {
    ((u32::from(grey) * 0x0001_0101) | 0xff00_0000).to_le_bytes()
}

/// How many rows are converted before they are written.
///
/// Enough that a write is worth the call, and few enough that the converted
/// pixels are still in the processor's cache when they are copied out.
#[cfg_attr(not(feature = "device-write"), allow(dead_code))]
const BAND_ROWS: usize = 16;

/// Writes rendered grey rows straight into `region` of the framebuffer.
///
/// What [`RegionSnapshot::from_grayscale`] followed by [`write_region`] does,
/// without the snapshot: a full page of one is six to ten megabytes, built and
/// thrown away again for every page turned, and touching that much new memory
/// took longer than filling it. The same promises hold: the placement is
/// validated before anything is written, and a row that is not exactly as wide
/// as the region, or one row too many, is refused rather than written shifted.
///
/// # Errors
///
/// Returns an error when the region is invalid for `geometry`, the rows are
/// not the region's, or the write fails.
#[cfg(feature = "device-write")]
pub fn write_grey_rows<'a>(
    framebuffer: &File,
    geometry: SurfaceGeometry,
    region: Rect,
    rows: impl IntoIterator<Item = &'a [u8]>,
) -> Result<Duration, SurfaceError> {
    write_rows(framebuffer, geometry, region, rows, 1, |source, target| {
        for (pixel, grey) in target
            .chunks_exact_mut(SUPPORTED_BYTES_PER_PIXEL)
            .zip(source)
        {
            pixel.copy_from_slice(&grey_word(*grey));
        }
    })
}

/// [`write_grey_rows`] for rows of RGB, each channel going to the byte
/// `order` names.
///
/// # Errors
///
/// As [`write_grey_rows`].
#[cfg(feature = "device-write")]
pub fn write_rgb_rows<'a>(
    framebuffer: &File,
    geometry: SurfaceGeometry,
    region: Rect,
    rows: impl IntoIterator<Item = &'a [u8]>,
    order: ChannelOrder,
) -> Result<Duration, SurfaceError> {
    write_rows(framebuffer, geometry, region, rows, 3, |source, target| {
        for (pixel, colour) in target
            .chunks_exact_mut(SUPPORTED_BYTES_PER_PIXEL)
            .zip(source.chunks_exact(3))
        {
            order.store(pixel, [colour[0], colour[1], colour[2]]);
        }
    })
}

/// Converts rows a band at a time and writes each band, returning how long
/// the converting took.
#[cfg(feature = "device-write")]
fn write_rows<'a>(
    framebuffer: &File,
    geometry: SurfaceGeometry,
    region: Rect,
    rows: impl IntoIterator<Item = &'a [u8]>,
    bytes_per_source_pixel: usize,
    convert: impl Fn(&[u8], &mut [u8]),
) -> Result<Duration, SurfaceError> {
    let placement = RegionPlacement::new(geometry, region)?;
    let source_bytes = (region.width as usize).saturating_mul(bytes_per_source_pixel);
    let mut band = vec![0_u8; placement.row_bytes.saturating_mul(BAND_ROWS)];
    let mut converting = Duration::ZERO;
    let mut rows = rows.into_iter();
    let mut written = 0_u32;
    loop {
        let started = Instant::now();
        let mut held = 0_usize;
        for (source, target) in rows
            .by_ref()
            .take(BAND_ROWS)
            .zip(band.chunks_exact_mut(placement.row_bytes))
        {
            if source.len() != source_bytes {
                return Err(SurfaceError::RegionMismatch);
            }
            convert(source, target);
            held += 1;
        }
        converting += started.elapsed();
        if held == 0 {
            break;
        }
        let after = u32::try_from(held)
            .ok()
            .and_then(|held| written.checked_add(held))
            .filter(|after| *after <= region.height)
            .ok_or(SurfaceError::RegionMismatch)?;
        let row_offset = |row| {
            placement
                .row_offset(row)
                .ok_or(SurfaceError::RegionOutsideMemory)
        };
        if placement.is_contiguous() {
            write_all_at(
                framebuffer,
                &band[..held * placement.row_bytes],
                row_offset(written)?,
            )?;
        } else {
            for (row, pixels) in (written..after).zip(band.chunks_exact(placement.row_bytes)) {
                write_all_at(framebuffer, pixels, row_offset(row)?)?;
            }
        }
        written = after;
    }
    if written == region.height {
        Ok(converting)
    } else {
        Err(SurfaceError::RegionMismatch)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        read_region, ChannelOrder, RegionPlacement, RegionSnapshot, SurfaceError, SurfaceGeometry,
        ALPHA_BYTE_INDEX, SUPPORTED_BYTES_PER_PIXEL,
    };
    use crate::refresh::Rect;
    use kobo_profile::{
        Bitfield, CLARA_COLOUR_393, ELIPSA_2E_389, LIBRA_2_388, SUPPORTED_PROFILES,
    };

    #[test]
    fn every_colour_profile_names_a_byte_for_each_channel() {
        for profile in SUPPORTED_PROFILES {
            if profile.colour_panel {
                assert!(
                    ChannelOrder::from_profile(profile).is_some(),
                    "{} channel layout",
                    profile.id
                );
            }
        }
        // The Elipsa 2E reports no bitfields at all. It is greyscale, so
        // nothing asks; the point is that the answer is `None`, not a guess.
        assert!(ChannelOrder::from_profile(&ELIPSA_2E_389).is_none());
        let mediatek = ChannelOrder::from_profile(&CLARA_COLOUR_393).expect("resolves");
        assert_eq!((mediatek.red, mediatek.green, mediatek.blue), (0, 1, 2));
        let imx = ChannelOrder::from_profile(&LIBRA_2_388).expect("resolves");
        assert_eq!((imx.red, imx.green, imx.blue), (2, 1, 0));
    }

    #[test]
    fn a_channel_layout_that_is_not_whole_bytes_is_refused() {
        let byte = |offset| Bitfield {
            offset,
            length: 8,
            msb_right: 0,
        };
        assert!(ChannelOrder::from_bitfields(byte(0), byte(8), byte(16)).is_some());
        // 5-6-5 packing, two channels in one byte, and a channel over alpha.
        assert!(ChannelOrder::from_bitfields(
            Bitfield {
                offset: 11,
                length: 5,
                msb_right: 0
            },
            Bitfield {
                offset: 5,
                length: 6,
                msb_right: 0
            },
            Bitfield {
                offset: 0,
                length: 5,
                msb_right: 0
            },
        )
        .is_none());
        assert!(ChannelOrder::from_bitfields(byte(0), byte(0), byte(16)).is_none());
        assert!(ChannelOrder::from_bitfields(byte(0), byte(8), byte(24)).is_none());
    }

    #[test]
    fn colour_pixels_land_in_the_bytes_the_layout_names() {
        let region = Rect {
            x: 4,
            y: 4,
            width: 2,
            height: 1,
        };
        let rgb = [10, 20, 30, 40, 50, 60];
        let mediatek = ChannelOrder::from_profile(&CLARA_COLOUR_393).expect("resolves");
        let snapshot = RegionSnapshot::from_rgb(CLARA, region, &rgb, mediatek).expect("built");
        assert_eq!(snapshot.pixels(), &[10, 20, 30, 255, 40, 50, 60, 255]);

        let imx = ChannelOrder::from_profile(&LIBRA_2_388).expect("resolves");
        let snapshot = RegionSnapshot::from_rgb(CLARA, region, &rgb, imx).expect("built");
        assert_eq!(snapshot.pixels(), &[30, 20, 10, 255, 60, 50, 40, 255]);

        // A grey image written through either path is byte-identical.
        let grey = RegionSnapshot::from_grayscale(CLARA, region, &[7, 9]).expect("built");
        let as_colour =
            RegionSnapshot::from_rgb(CLARA, region, &[7, 7, 7, 9, 9, 9], imx).expect("built");
        assert!(grey.matches(&as_colour));

        assert!(matches!(
            RegionSnapshot::from_rgb(CLARA, region, &rgb[..5], mediatek),
            Err(SurfaceError::RegionMismatch)
        ));
    }

    #[test]
    fn colour_rows_from_a_wider_image_match_the_copied_region() {
        let region = Rect {
            x: 4,
            y: 4,
            width: 2,
            height: 2,
        };
        let order = ChannelOrder::from_profile(&LIBRA_2_388).expect("resolves");
        // A three-pixel-wide image of which the middle two columns are wanted.
        let image = [
            [0, 0, 0, 10, 20, 30, 40, 50, 60, 0, 0, 0],
            [0, 0, 0, 70, 80, 90, 11, 12, 13, 0, 0, 0],
        ];
        let rows = image.iter().map(|row| &row[3..9]);
        let from_rows = RegionSnapshot::from_rgb_rows(CLARA, region, rows, order).expect("built");
        let copied = RegionSnapshot::from_rgb(
            CLARA,
            region,
            &[10, 20, 30, 40, 50, 60, 70, 80, 90, 11, 12, 13],
            order,
        )
        .expect("built");
        assert!(from_rows.matches(&copied));

        let short = image.iter().take(1).map(|row| &row[3..9]);
        assert!(matches!(
            RegionSnapshot::from_rgb_rows(CLARA, region, short, order),
            Err(SurfaceError::RegionMismatch)
        ));
        let narrow = image.iter().map(|row| &row[3..8]);
        assert!(matches!(
            RegionSnapshot::from_rgb_rows(CLARA, region, narrow, order),
            Err(SurfaceError::RegionMismatch)
        ));
        let long = image.iter().chain(image.iter()).map(|row| &row[3..9]);
        assert!(matches!(
            RegionSnapshot::from_rgb_rows(CLARA, region, long, order),
            Err(SurfaceError::RegionMismatch)
        ));
    }

    const CLARA: SurfaceGeometry = SurfaceGeometry {
        width: 1072,
        height: 1448,
        stride: 4288,
        bits_per_pixel: 32,
        memory_length: 6_243_328,
    };

    #[test]
    fn places_the_verified_smoke_region() {
        let placement = RegionPlacement::new(
            CLARA,
            Rect {
                x: 512,
                y: 704,
                width: 32,
                height: 32,
            },
        )
        .expect("region is inside the screen");
        assert_eq!(placement.row_bytes(), 128);
        assert_eq!(placement.total_bytes(), 4096);
        assert_eq!(placement.row_offset(0), Some(704 * 4288 + 512 * 4));
        assert_eq!(placement.row_offset(31), Some(735 * 4288 + 512 * 4));
        assert!(!placement.is_contiguous());
    }

    #[test]
    fn a_full_width_region_is_one_contiguous_span() {
        let placement = RegionPlacement::new(
            CLARA,
            Rect {
                x: 0,
                y: 300,
                width: CLARA.width,
                height: 40,
            },
        )
        .expect("region is inside the screen");
        assert!(placement.is_contiguous());
        assert_eq!(placement.total_bytes(), 40 * 4288);
    }

    #[test]
    fn grayscale_expansion_writes_one_rgba_pixel_at_a_time() {
        let region = Rect {
            x: 20,
            y: 30,
            width: 3,
            height: 1,
        };
        let snapshot = RegionSnapshot::from_grayscale(CLARA, region, &[0, 127, 255])
            .expect("grayscale region");
        assert_eq!(
            snapshot.pixels(),
            [0, 0, 0, 255, 127, 127, 127, 255, 255, 255, 255, 255]
        );
    }

    #[test]
    fn rejects_regions_that_leave_the_screen() {
        for region in [
            Rect {
                x: 1072,
                y: 0,
                width: 1,
                height: 1,
            },
            Rect {
                x: 0,
                y: 1448,
                width: 1,
                height: 1,
            },
            Rect {
                x: 1040,
                y: 0,
                width: 64,
                height: 1,
            },
            Rect {
                x: 0,
                y: 0,
                width: 0,
                height: 8,
            },
            Rect {
                x: u32::MAX,
                y: 0,
                width: 8,
                height: 8,
            },
        ] {
            assert!(matches!(
                RegionPlacement::new(CLARA, region),
                Err(SurfaceError::RegionOutsideScreen)
            ));
        }
    }

    #[test]
    fn rejects_unsupported_or_inconsistent_surfaces() {
        let mut geometry = CLARA;
        geometry.bits_per_pixel = 16;
        assert!(matches!(
            RegionPlacement::new(
                geometry,
                Rect {
                    x: 0,
                    y: 0,
                    width: 8,
                    height: 8
                }
            ),
            Err(SurfaceError::UnsupportedPixelFormat)
        ));

        let mut short_stride = CLARA;
        short_stride.stride = 1024;
        assert!(matches!(
            RegionPlacement::new(
                short_stride,
                Rect {
                    x: 0,
                    y: 0,
                    width: 8,
                    height: 8
                }
            ),
            Err(SurfaceError::InconsistentGeometry)
        ));

        let mut short_memory = CLARA;
        short_memory.memory_length = 4288;
        assert!(matches!(
            RegionPlacement::new(
                short_memory,
                Rect {
                    x: 0,
                    y: 0,
                    width: 8,
                    height: 8
                }
            ),
            Err(SurfaceError::InconsistentGeometry)
        ));
    }

    #[test]
    fn inversion_preserves_alpha_and_is_its_own_inverse() {
        let placement = RegionPlacement::new(
            CLARA,
            Rect {
                x: 0,
                y: 0,
                width: 2,
                height: 1,
            },
        )
        .expect("region is inside the screen");
        let snapshot = RegionSnapshot {
            placement,
            pixels: vec![0x10, 0x20, 0x30, 0xff, 0x01, 0x02, 0x03, 0x7f],
        };
        let inverted = snapshot.inverted_rgb();
        assert_eq!(
            inverted.pixels(),
            [0xef, 0xdf, 0xcf, 0xff, 0xfe, 0xfd, 0xfc, 0x7f]
        );
        for (index, byte) in inverted.pixels().iter().enumerate() {
            if index % SUPPORTED_BYTES_PER_PIXEL == ALPHA_BYTE_INDEX {
                assert_eq!(*byte, snapshot.pixels()[index]);
            }
        }
        assert!(inverted.inverted_rgb().matches(&snapshot));
        assert!(!inverted.matches(&snapshot));
    }

    #[test]
    fn reads_exact_region_rows_from_a_file() {
        let geometry = SurfaceGeometry {
            width: 4,
            height: 3,
            stride: 24,
            bits_per_pixel: 32,
            memory_length: 72,
        };
        let path = std::env::temp_dir().join(format!(
            "kobo-surface-{}-{}.bin",
            std::process::id(),
            line!()
        ));
        let contents: Vec<u8> = (0..72_u8).collect();
        std::fs::write(&path, &contents).expect("write fixture");
        let file = std::fs::File::open(&path).expect("open fixture");
        let snapshot = read_region(
            &file,
            geometry,
            Rect {
                x: 1,
                y: 1,
                width: 2,
                height: 2,
            },
        )
        .expect("read region");
        drop(file);
        std::fs::remove_file(&path).expect("remove fixture");
        assert_eq!(
            snapshot.pixels(),
            [28, 29, 30, 31, 32, 33, 34, 35, 52, 53, 54, 55, 56, 57, 58, 59]
        );
    }

    /// Writing rows straight out must leave the panel exactly as building a
    /// snapshot and writing that did, over the whole panel, over part of it,
    /// and over a region with fewer rows than a band or a few more.
    #[cfg(feature = "device-write")]
    #[test]
    fn rows_written_straight_out_leave_the_bytes_a_snapshot_would() {
        use super::{write_grey_rows, write_region, write_rgb_rows};
        use std::io::Read as _;
        let geometry = SurfaceGeometry {
            width: 60,
            height: 50,
            stride: 60 * 4,
            bits_per_pixel: 32,
            memory_length: 60 * 4 * 50,
        };
        let folder = std::env::temp_dir().join(format!("kobo-hal-rows-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        let panel = |name: &str| {
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(true)
                .open(folder.join(name))
                .expect("a file");
            file.set_len(geometry.memory_length).expect("its length");
            file
        };
        let bytes = |name: &str| {
            let mut bytes = Vec::new();
            std::fs::File::open(folder.join(name))
                .expect("the file")
                .read_to_end(&mut bytes)
                .expect("its bytes");
            bytes
        };
        for (x, y, width, height) in [
            (0, 0, 60, 50),
            (0, 3, 60, 16),
            (7, 5, 20, 33),
            (59, 49, 1, 1),
        ] {
            let region = Rect {
                x,
                y,
                width,
                height,
            };
            let across = width as usize;
            let grey: Vec<u8> = (0..across * height as usize)
                .map(|at| u8::try_from(at * 37 % 251).unwrap())
                .collect();
            let rgb: Vec<u8> = (0..grey.len() * 3)
                .map(|at| u8::try_from(at * 91 % 253).unwrap())
                .collect();
            let (old, new) = (panel("old"), panel("new"));
            write_region(
                &old,
                geometry,
                &RegionSnapshot::from_grayscale(geometry, region, &grey).expect("a snapshot"),
            )
            .expect("the old way");
            write_grey_rows(&new, geometry, region, grey.chunks_exact(across))
                .expect("the new way");
            assert_eq!(bytes("old"), bytes("new"), "grey {region:?}");
            for profile in [&CLARA_COLOUR_393, &LIBRA_2_388] {
                let order = ChannelOrder::from_profile(profile).expect("resolves");
                write_region(
                    &old,
                    geometry,
                    &RegionSnapshot::from_rgb(geometry, region, &rgb, order).expect("a snapshot"),
                )
                .expect("the old way");
                write_rgb_rows(&new, geometry, region, rgb.chunks_exact(across * 3), order)
                    .expect("the new way");
                assert_eq!(bytes("old"), bytes("new"), "colour {region:?} {order:?}");
            }
            let short = grey.chunks_exact(across).take(height as usize - 1);
            assert!(write_grey_rows(&new, geometry, region, short).is_err());
            let long = grey
                .chunks_exact(across)
                .chain(std::iter::once(&grey[..across]));
            assert!(write_grey_rows(&new, geometry, region, long).is_err());
            assert!(write_grey_rows(&new, geometry, region, rgb.chunks_exact(across * 3)).is_err());
        }
        std::fs::remove_dir_all(&folder).expect("tidied");
    }
}
