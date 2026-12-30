//! Print-sized PNGs must never be expanded to a full RGBA canvas on a reader.
//! Accumulate one output scanline at a time and yield between groups of rows.
use std::io::Cursor;
use std::time::{Duration, Instant};

use kobo_image::Picture;
use png::{BitDepth, ColorType, Decoder, Reader, Transformations};

pub(super) const MAX_FILE: usize = 24 * 1024 * 1024;
const MAX_SIDE: u32 = 24_576;
const MAX_AREA: u64 = 128 * 1024 * 1024;

/// This path is only for large, non-interlaced PNGs. The normal decoder
/// handles small images and formats with orientation metadata.
fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() > MAX_FILE || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let mut decoder = Decoder::new(Cursor::new(bytes));
    let info = decoder.read_header_info().ok()?;
    let (w, h) = (info.width, info.height);
    let area = u64::from(w) * u64::from(h);
    (w > 0
        && h > 0
        && w.max(h) <= MAX_SIDE
        && area <= MAX_AREA
        && !info.interlaced
        && (area > 2_500_000 || bytes.len() > kobo_image::MAX_SOURCE_BYTES))
        .then_some((w, h))
}

pub(super) fn dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    #[cfg(feature = "raster")]
    if let Some(size) = super::vectors::dimensions(bytes) {
        return Some(size);
    }
    png_size(bytes)
        .or_else(|| photo(bytes).map(|p| p.size()))
        .or_else(|| sequential(bytes))
}

fn photo(bytes: &[u8]) -> Option<super::preview::Preview> {
    if !bytes.starts_with(&[255, 216]) || kobo_image::size(bytes).is_ok() {
        return None;
    }
    super::preview::Preview::parse(bytes)
}

// A baseline JPEG can be decoded directly at half, quarter or eighth
// resolution. Never send a progressive frame down this path: its coefficient
// buffer is proportional to the *unscaled* area even at eighth resolution.
fn sequential(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() > MAX_FILE || !bytes.starts_with(&[255, 216]) || kobo_image::size(bytes).is_ok()
    {
        return None;
    }
    let mut decoder = jpeg_decoder::Decoder::new(bytes);
    decoder.read_info().ok()?;
    let info = decoder.info()?;
    let (width, height) = (u32::from(info.width), u32::from(info.height));
    (info.coding_process == jpeg_decoder::CodingProcess::DctSequential
        && width.max(height) <= MAX_SIDE
        && u64::from(width) * u64::from(height) <= MAX_AREA)
        .then_some((width, height))
}

fn scaled_photo(bytes: &[u8], fit: (u32, u32)) -> Option<Picture> {
    let mut decoder = jpeg_decoder::Decoder::new(bytes);
    decoder.set_max_decoding_buffer_size(16 * 1024 * 1024);
    let (width, height) = decoder
        .scale(u16::try_from(fit.0).ok()?, u16::try_from(fit.1).ok()?)
        .ok()?;
    let (w, h) = (u32::from(width), u32::from(height));
    if u64::from(w) * u64::from(h) > kobo_image::MAX_PIXELS {
        return None;
    }
    let pixels = decoder.decode().ok()?;
    let image = match decoder.info()?.pixel_format {
        jpeg_decoder::PixelFormat::L8 => Picture::from_grey(w, h, pixels),
        jpeg_decoder::PixelFormat::RGB24 => Picture::from_rgb(w, h, pixels),
        _ => return None,
    }
    .ok()?;
    image.fit(fit.0, fit.1).ok()
}

/// A photograph decoded only as large as it takes to cover `width` by
/// `height`, for a picture a fraction of its size.
///
/// A cover is a few million pixels and its place on a shelf is a hundred
/// thousand. Decoded whole and then reduced, a shelf of six took several
/// seconds, and one past the pixel limit had no cover at all.
///
/// `None` for anything this does not save on or cannot do, which is for the
/// ordinary decoder to answer: another format, a progressive file, whose
/// coefficients are held at full size whatever is asked for, a photograph
/// stored on its side, or one already close to the size wanted.
#[must_use]
pub fn shrunk_photo(bytes: &[u8], width: u32, height: u32) -> Option<Picture> {
    if bytes.len() > MAX_FILE
        || !bytes.starts_with(&[255, 216])
        || !kobo_image::stands_upright(bytes)
    {
        return None;
    }
    let mut decoder = jpeg_decoder::Decoder::new(bytes);
    decoder.set_max_decoding_buffer_size(16 * 1024 * 1024);
    decoder.read_info().ok()?;
    let info = decoder.info()?;
    let source = (u32::from(info.width), u32::from(info.height));
    if info.coding_process != jpeg_decoder::CodingProcess::DctSequential
        || source.0.max(source.1) > MAX_SIDE
        || u64::from(source.0) * u64::from(source.1) > MAX_AREA
    {
        return None;
    }
    let across = (height * source.0).div_ceil(source.1).max(width);
    let down = (width * source.1).div_ceil(source.0).max(height);
    let (w, h) = decoder
        .scale(u16::try_from(across).ok()?, u16::try_from(down).ok()?)
        .ok()?;
    let (w, h) = (u32::from(w), u32::from(h));
    if (w, h) == source || w < width || h < height {
        return None;
    }
    let pixels = decoder.decode().ok()?;
    match decoder.info()?.pixel_format {
        jpeg_decoder::PixelFormat::L8 => Picture::from_grey(w, h, pixels),
        jpeg_decoder::PixelFormat::RGB24 => Picture::from_rgb(w, h, pixels),
        _ => return None,
    }
    .ok()
}

#[derive(Debug)]
pub(super) enum Large {
    Png(Box<Reduction>),
    Whole(Box<Whole>),
    Photo(Box<super::preview::Preview>, (u32, u32)),
}

type PlateDecoder = fn(&[u8], (u32, u32), Option<&kobo_doc::Document>) -> Option<Picture>;

/// A plate drawn in one pass, and what it is drawn from.
#[derive(Debug)]
pub(super) struct Whole {
    bytes: Vec<u8>,
    fit: (u32, u32),
    decode: PlateDecoder,
}

impl Large {
    pub(super) fn start(bytes: &[u8], bounds: (u32, u32)) -> Option<Self> {
        if let Some(mut image) = photo(bytes) {
            image.load(bytes);
            return Some(Self::Photo(Box::new(image), bounds));
        }
        #[cfg(feature = "raster")]
        if let Some(source) = super::vectors::dimensions(bytes) {
            return Some(Self::whole(
                bytes,
                kobo_image::fitted_size(source, bounds.0, bounds.1),
                super::vectors::draw_with_fonts,
            ));
        }
        if let Some(source) = sequential(bytes) {
            return Some(Self::whole(
                bytes,
                kobo_image::fitted_size(source, bounds.0, bounds.1),
                |bytes, fit, _| scaled_photo(bytes, fit),
            ));
        }
        Reduction::start(bytes, bounds).map(Box::new).map(Self::Png)
    }

    /// These decoders have no scanline iterator, so the picture is drawn in
    /// one go, in a pass of its own like every other plate. It used to be
    /// drawn on a second thread, which an application may not start: the
    /// figure never came and held up every one after it.
    fn whole(bytes: &[u8], fit: (u32, u32), decode: PlateDecoder) -> Self {
        Self::Whole(Box::new(Whole {
            bytes: bytes.to_vec(),
            fit,
            decode,
        }))
    }
    pub(super) fn advance(
        &mut self,
        colour: bool,
        document: Option<&kobo_doc::Document>,
    ) -> Result<Option<Picture>, ()> {
        match self {
            Self::Png(scan) => scan.advance(colour),
            Self::Whole(plate) => (plate.decode)(&plate.bytes, plate.fit, document)
                .map(|picture| {
                    Some(if colour {
                        picture
                    } else {
                        picture.into_grey_picture()
                    })
                })
                .ok_or(()),
            Self::Photo(scan, bounds) => scan
                .advance(colour)?
                .map(|p| p.fit(bounds.0, bounds.1).map_err(|_| ()))
                .transpose(),
        }
    }
}

pub(super) struct Reduction {
    reader: Reader<Cursor<Vec<u8>>>,
    channels: usize,
    width: u32,
    height: u32,
    y: u32,
    output: Vec<u8>,
    sums: Vec<[u64; 4]>,
    columns: Vec<usize>,
}

impl std::fmt::Debug for Reduction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reduction")
            .field("row", &self.y)
            .finish_non_exhaustive()
    }
}

impl Reduction {
    pub(super) fn start(bytes: &[u8], bounds: (u32, u32)) -> Option<Self> {
        let source = png_size(bytes)?;
        let (width, height) = kobo_image::fitted_size(source, bounds.0, bounds.1);
        let area = u64::from(width) * u64::from(height);
        if area == 0 || area > kobo_image::MAX_PIXELS {
            return None;
        }
        let mut decoder = Decoder::new(Cursor::new(bytes.to_owned()));
        decoder.set_ignore_text_chunk(true);
        decoder.set_ignore_iccp_chunk(true);
        decoder.set_transformations(Transformations::EXPAND | Transformations::STRIP_16);
        let reader = decoder.read_info().ok()?;
        let (colour, BitDepth::Eight) = reader.output_color_type() else {
            return None;
        };
        if colour == ColorType::Indexed {
            return None;
        }
        let columns = (0..source.0)
            .map(|x| (x * width / source.0) as usize)
            .collect();
        Some(Self {
            reader,
            channels: colour.samples(),
            width,
            height,
            y: 0,
            output: Vec::with_capacity(usize::try_from(area).ok()? * 3),
            sums: vec![[0; 4]; width as usize],
            columns,
        })
    }

    /// None means another pass is needed. A corrupt row discards the plate.
    pub(super) fn advance(&mut self, colour: bool) -> Result<Option<Picture>, ()> {
        let started = Instant::now();
        let rows = self.reader.info().height;
        while self.y < rows {
            let row = self.reader.next_row().map_err(|_| ())?.ok_or(())?;
            for (pixel, &column) in row.data().chunks_exact(self.channels).zip(&self.columns) {
                let (r, g, b, alpha) = match pixel {
                    [v] => (*v, *v, *v, 255),
                    [v, a] => (*v, *v, *v, *a),
                    [r, g, b] => (*r, *g, *b, 255),
                    [r, g, b, a] => (*r, *g, *b, *a),
                    _ => return Err(()),
                };
                let a = u64::from(alpha);
                let white = 255 * (255 - a);
                let sum = &mut self.sums[column];
                sum[0] += u64::from(r) * a + white;
                sum[1] += u64::from(g) * a + white;
                sum[2] += u64::from(b) * a + white;
                sum[3] += 255;
            }
            let line = self.y * self.height / rows;
            self.y += 1;
            if self.y * self.height / rows != line {
                for sum in &mut self.sums {
                    let count = sum[3].max(1);
                    for value in &sum[..3] {
                        self.output
                            .push(u8::try_from((value + count / 2) / count).unwrap_or(255));
                    }
                    *sum = [0; 4];
                }
            }
            if started.elapsed() >= Duration::from_millis(35) {
                return Ok(None);
            }
        }
        self.reader.finish().map_err(|_| ())?;
        let picture = Picture::from_rgb(self.width, self.height, std::mem::take(&mut self.output))
            .map_err(|_| ())?;
        Ok(Some(if colour {
            picture
        } else {
            picture.into_grey_picture()
        }))
    }
}

/// A full transport packet may be just the first range of a print plate.
/// Only request a continuation when the format and terminator justify it.
#[derive(Debug, Default)]
pub(super) struct Transfer(Vec<u8>);
impl Transfer {
    pub(super) fn offset(&self) -> u32 {
        u32::try_from(self.0.len()).unwrap_or_default()
    }

    pub(super) fn take(&mut self, bytes: &[u8]) -> Option<Vec<u8>> {
        if bytes.is_empty()
            || self.0.len().saturating_add(bytes.len()) > MAX_FILE
            || (bytes.len() == super::MAX_PICTURE_BYTES as usize && self.0.starts_with(bytes))
        {
            self.0.clear();
            return Some(Vec::new());
        }
        // Geometric growth would retain a 32 MiB allocation for a 17 MiB
        // photo for the lifetime of the open paper.
        self.0.reserve_exact(bytes.len());
        self.0.extend_from_slice(bytes);
        if bytes.len() == super::MAX_PICTURE_BYTES as usize
            && self.0.len() < MAX_FILE
            && ((self.0.starts_with(&[255, 216]) && !self.0.ends_with(&[255, 217]))
                || (self.0.starts_with(b"\x89PNG\r\n\x1a\n")
                    && !self.0.ends_with(b"IEND\xaeB`\x82"))
                || (self.0.starts_with(b"<svg ") && !self.0.ends_with(b"</svg>")))
        {
            return None;
        }
        Some(std::mem::take(&mut self.0))
    }
}

#[cfg(test)]
mod tests {
    use super::{Large, Reduction, Transfer};
    #[test]
    fn ranges_stop_at_the_png_terminator_and_never_cross_files() {
        let mut range = Transfer::default();
        let mut packet = vec![0; crate::MAX_PICTURE_BYTES as usize];
        packet[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        assert!(range.take(&packet).is_none());
        assert_eq!(range.offset(), crate::MAX_PICTURE_BYTES);
        let file = range.take(b"IEND\xaeB`\x82").unwrap();
        assert_eq!(file.len(), packet.len() + 8);
        assert_eq!(range.offset(), 0);
        assert!(range.take(&packet).is_none());
        assert!(range.take(&packet).unwrap().is_empty());
        assert_eq!(range.offset(), 0);
    }

    /// A photograph past the ordinary decoder's bound, in colour, which is
    /// the picture the JPEG decoder used to start a thread for.
    fn large_photograph() -> Vec<u8> {
        let (width, height) = (3200, 2400);
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 90)
            .encode(
                &[200, 60, 60].repeat(width as usize * height as usize),
                width,
                height,
                image::ExtendedColorType::Rgb8,
            )
            .expect("a photograph");
        assert!(kobo_image::size(&bytes).is_err());
        bytes
    }

    #[test]
    fn a_large_photograph_is_drawn_in_the_pass_that_asks_for_it() {
        let bytes = large_photograph();
        let mut plate = Large::start(&bytes, (800, 800)).expect("a large photograph");
        assert!(matches!(plate, Large::Whole(_)));
        let picture = plate
            .advance(true, None)
            .expect("a photograph that can be read")
            .expect("drawn in one pass, with no thread to wait for");
        assert_eq!((picture.width(), picture.height()), (800, 600));

        // Cut inside the header, so there is nothing to draw: the figure is
        // given up at once and the next one gets its turn.
        let mut broken = Large::whole(&bytes[..300], (800, 600), |bytes, fit, _| {
            super::scaled_photo(bytes, fit)
        });
        assert!(broken.advance(true, None).is_err());
    }

    #[cfg(feature = "raster")]
    #[test]
    fn a_vector_figure_is_drawn_in_the_pass_that_asks_for_it() {
        let drawing = br##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="200" viewBox="0 0 400 200"><rect width="400" height="200" fill="#000"/></svg>"##;
        let mut plate = Large::start(drawing, (800, 800)).expect("a vector figure");
        assert!(matches!(plate, Large::Whole(_)));
        assert!(plate.advance(false, None).expect("a drawing").is_some());
    }

    #[test]
    fn a_print_plate_is_averaged_by_row_and_transparency_is_paper() {
        let mut data = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut data, 2600, 2400);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().expect("png");
            writer
                .write_image_data(&[0, 0, 0, 0, 0, 0, 0, 255].repeat(1300 * 2400))
                .expect("pixels");
        }
        assert!(kobo_image::size(&data).is_err());
        let mut reduction = Reduction::start(&data, (260, 240)).expect("oversized PNG");
        loop {
            if let Some(picture) = reduction.advance(false).expect("valid scanline") {
                assert_eq!((picture.width(), picture.height()), (260, 240));
                assert!(picture.grey().iter().all(|&v| v.abs_diff(128) <= 1));
                break;
            }
        }
        data.truncate(data.len() / 2);
        let mut broken = Reduction::start(&data, (260, 240)).expect("header remains");
        while let Ok(page) = broken.advance(false) {
            assert!(page.is_none(), "partial PNG was accepted");
        }
    }
}
