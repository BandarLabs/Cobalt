//! Reading page pictures out of what a sender prints.
//!
//! A sender that prints to a printer with no driver sends each page as a
//! picture, in one of two run-length formats: the one the printing standard
//! requires, and the one phones and computers from one maker send instead.
//! Both are a short header for the document, then for each page a header
//! with its size and the rows of the picture, compressed the same way. This
//! reads either, one page at a time, straight off the connection.
//!
//! # Why a page is shrunk while it is read
//!
//! The reader says its paper is its own screen, and a sender that honours
//! that sends pages that fit. A sender is not obliged to honour it. One that
//! falls back to office paper at a fine resolution sends a page of tens of
//! millions of pixels, and the reader has a few hundred megabytes for the
//! runtime and every open application. So a page is never held at the size
//! it was sent: rows are averaged into the page as they arrive, by a whole
//! number chosen from the page's header, and the largest thing in memory is
//! the page as it will be kept.

use std::io::{self, BufReader, Read};

/// The marks the two formats open with.
const STANDARD_MARK: &[u8; 4] = b"RaS2";
const OTHER_MARK: &[u8; 8] = b"UNIRAST\0";
/// How long the standard format's page header is.
const STANDARD_HEADER: usize = 1796;
/// How long the other format's page header is.
const OTHER_HEADER: usize = 32;
/// The colour spaces of the standard format that are taken: grey, and two
/// kinds of red, green and blue, which are turned to grey.
const SPACE_GREY: u32 = 18;
const SPACE_RGB: u32 = 19;
const SPACE_WIDE_RGB: u32 = 20;

/// Which of the two formats a document is in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    /// The format the printing standard requires of every printer.
    Standard,
    /// The format phones and computers from one maker send.
    Other,
}

/// What bounds a page.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    /// The widest and tallest page a sender may describe. Past this the
    /// document is refused before a row is read.
    pub sent_width: u32,
    pub sent_height: u32,
    /// The most pixels a page is kept at. A larger page is shrunk to fit.
    pub kept_pixels: u64,
}

/// One page, as it will be kept: grey, a byte a pixel, white at 255.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Page {
    pub width: u32,
    pub height: u32,
    pub grey: Vec<u8>,
}

/// Why a document could not be read.
#[derive(Debug)]
pub enum Fault {
    /// The connection ended or failed in the middle of the document.
    Stream(io::Error),
    /// The bytes are not pages in a format the reader takes.
    Format(&'static str),
}

impl From<io::Error> for Fault {
    fn from(error: io::Error) -> Self {
        Self::Stream(error)
    }
}

/// The pages of one document, read as they are asked for.
#[derive(Debug)]
pub struct Pages<R: Read> {
    stream: BufReader<R>,
    format: Format,
    limits: Limits,
    /// How many pages the other format said are still to come. The standard
    /// format does not have to say, and ends when the stream does.
    left: Option<u32>,
}

/// What one page's header says.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Shape {
    width: u32,
    height: u32,
    /// Bytes in one pixel as sent: one for grey, three for colour.
    unit: usize,
}

impl<R: Read> Pages<R> {
    /// Opens a document, reading far enough to tell which format it is.
    ///
    /// # Errors
    ///
    /// When the stream ends before the opening mark, or the mark is neither
    /// format's.
    pub fn open(stream: R, limits: Limits) -> Result<Self, Fault> {
        let mut stream = BufReader::with_capacity(32 * 1024, stream);
        let mut mark = [0_u8; 4];
        stream.read_exact(&mut mark)?;
        if &mark == STANDARD_MARK {
            return Ok(Self {
                stream,
                format: Format::Standard,
                limits,
                left: None,
            });
        }
        let mut rest = [0_u8; 8];
        stream.read_exact(&mut rest)?;
        let opening = [&mark[..], &rest[..4]].concat();
        if opening != OTHER_MARK {
            return Err(Fault::Format(
                "not page pictures in a format the reader takes",
            ));
        }
        Ok(Self {
            stream,
            format: Format::Other,
            limits,
            // A count of none is a sender that did not know how many when
            // it began, and its document ends where the stream does.
            left: Some(u32::from_be_bytes([rest[4], rest[5], rest[6], rest[7]]))
                .filter(|pages| *pages > 0),
        })
    }

    /// Which format the document is in.
    #[must_use]
    pub const fn format(&self) -> Format {
        self.format
    }

    /// The next page, or `None` after the last.
    ///
    /// # Errors
    ///
    /// When the stream fails, a page describes itself as something the
    /// reader does not take, or its rows do not fit the size it gave.
    pub fn next_page(&mut self) -> Result<Option<Page>, Fault> {
        if self.left == Some(0) {
            return Ok(None);
        }
        let length = match self.format {
            Format::Standard => STANDARD_HEADER,
            Format::Other => OTHER_HEADER,
        };
        let mut header = vec![0_u8; length];
        if !read_whole_or_nothing(&mut self.stream, &mut header)? {
            // A sender that said how many pages it would send and stopped
            // short has lost the rest somewhere, and the pages that came are
            // not the document. Only one that did not say ends where its
            // stream does.
            if self.left.is_some() {
                return Err(Fault::Stream(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "the document ended before the pages it said it had",
                )));
            }
            return Ok(None);
        }
        let shape = match self.format {
            Format::Standard => standard_shape(&header)?,
            Format::Other => other_shape(&header)?,
        };
        if shape.width == 0
            || shape.height == 0
            || shape.width > self.limits.sent_width
            || shape.height > self.limits.sent_height
        {
            return Err(Fault::Format("a page of a size the reader does not take"));
        }
        if let Some(left) = self.left.as_mut() {
            *left -= 1;
        }
        self.rows(shape).map(Some)
    }

    /// Reads one page's rows into the page as it will be kept.
    fn rows(&mut self, shape: Shape) -> Result<Page, Fault> {
        let by = shrink_by(shape.width, shape.height, self.limits.kept_pixels);
        let width = shape.width / by;
        let height = shape.height / by;
        if width == 0 || height == 0 {
            return Err(Fault::Format("a page of a size the reader does not take"));
        }
        let across = to_usize(shape.width);
        let kept_across = to_usize(width);
        let step = to_usize(by);
        let mut grey = vec![0xff_u8; kept_across * to_usize(height)];
        let mut sent = vec![0_u8; across * shape.unit];
        let mut row = vec![0_u8; across];
        let mut sums = vec![0_u32; kept_across];
        let mut summed = 0;
        let mut kept = 0;
        let mut read = 0;
        while read < shape.height {
            let mut again = [0_u8; 1];
            self.stream.read_exact(&mut again)?;
            self.line(&mut sent, shape.unit)?;
            if shape.unit == 1 {
                row.copy_from_slice(&sent);
            } else {
                for (grey, pixel) in row.iter_mut().zip(sent.chunks_exact(shape.unit)) {
                    *grey = luma(pixel[0], pixel[1], pixel[2]);
                }
            }
            // The row stands for itself and for as many copies as the byte
            // before it said, but never for more rows than the page has.
            let copies = (u32::from(again[0]) + 1).min(shape.height - read);
            read += copies;
            for _ in 0..copies {
                if kept == to_usize(height) {
                    break;
                }
                let start = kept * kept_across;
                if step == 1 {
                    grey[start..start + kept_across].copy_from_slice(&row[..kept_across]);
                    kept += 1;
                    continue;
                }
                for (sum, block) in sums.iter_mut().zip(row.chunks_exact(step)) {
                    *sum += block.iter().map(|value| u32::from(*value)).sum::<u32>();
                }
                summed += 1;
                if summed == step {
                    let area = by * by;
                    for (pixel, sum) in grey[start..start + kept_across].iter_mut().zip(&mut sums) {
                        *pixel = u8::try_from(*sum / area).unwrap_or(u8::MAX);
                        *sum = 0;
                    }
                    summed = 0;
                    kept += 1;
                }
            }
        }
        Ok(Page {
            width,
            height,
            grey,
        })
    }

    /// Reads one compressed row into `sent`, which is a whole row long.
    ///
    /// A row is a string of runs. A run opens with a byte: up to 127 says
    /// the pixel after it is repeated that many times and once more; above
    /// 128 says that many fewer than 257 pixels follow as they are. In the
    /// other format 128 itself says the rest of the row is white; in the
    /// standard format it means nothing and is refused.
    fn line(&mut self, sent: &mut [u8], unit: usize) -> Result<(), Fault> {
        let mut at = 0;
        let mut pixel = [0_u8; 4];
        while at < sent.len() {
            let mut control = [0_u8; 1];
            self.stream.read_exact(&mut control)?;
            let control = usize::from(control[0]);
            if control == 128 {
                if self.format == Format::Standard {
                    return Err(Fault::Format("a run the format does not define"));
                }
                sent[at..].fill(0xff);
                return Ok(());
            }
            let (pixels, repeated) = if control < 128 {
                (control + 1, true)
            } else {
                (257 - control, false)
            };
            let end = at + pixels * unit;
            if end > sent.len() {
                return Err(Fault::Format("a run past the end of its row"));
            }
            if repeated {
                self.stream.read_exact(&mut pixel[..unit])?;
                for copy in sent[at..end].chunks_exact_mut(unit) {
                    copy.copy_from_slice(&pixel[..unit]);
                }
            } else {
                self.stream.read_exact(&mut sent[at..end])?;
            }
            at = end;
        }
        Ok(())
    }
}

/// Fills `buffer`, or reads nothing at all at the end of the stream. Returns
/// whether it was filled.
fn read_whole_or_nothing(stream: &mut impl Read, buffer: &mut [u8]) -> Result<bool, Fault> {
    let mut filled = 0;
    while filled < buffer.len() {
        match stream.read(&mut buffer[filled..]) {
            Ok(0) if filled == 0 => return Ok(false),
            Ok(0) => return Err(Fault::Format("a page header cut short")),
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(Fault::Stream(error)),
        }
    }
    Ok(true)
}

fn word(header: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
}

/// The standard format's page header: a long block of fixed fields, of which
/// five matter here. Each is four bytes, most significant first.
fn standard_shape(header: &[u8]) -> Result<Shape, Fault> {
    let width = word(header, 372);
    let height = word(header, 376);
    let bits_per_colour = word(header, 384);
    let bits_per_pixel = word(header, 388);
    let bytes_per_row = word(header, 392);
    let space = word(header, 400);
    let unit = match (space, bits_per_colour, bits_per_pixel) {
        (SPACE_GREY, 8, 8) => 1,
        (SPACE_RGB | SPACE_WIDE_RGB, 8, 24) => 3,
        _ => {
            return Err(Fault::Format(
                "a kind of page picture the reader does not take",
            ))
        }
    };
    if u64::from(bytes_per_row) != u64::from(width) * u64::try_from(unit).unwrap_or(u64::MAX) {
        return Err(Fault::Format("a page whose rows do not match its width"));
    }
    Ok(Shape {
        width,
        height,
        unit,
    })
}

/// The other format's page header: bits in a pixel, then the colour space,
/// with the width and height further in.
fn other_shape(header: &[u8]) -> Result<Shape, Fault> {
    let unit = match (header[0], header[1]) {
        (8, 0) => 1,
        (24, 1) => 3,
        _ => {
            return Err(Fault::Format(
                "a kind of page picture the reader does not take",
            ))
        }
    };
    Ok(Shape {
        width: word(header, 12),
        height: word(header, 16),
        unit,
    })
}

/// The whole number a page of this size is shrunk by, each way, to be kept
/// at no more than `kept_pixels`.
fn shrink_by(width: u32, height: u32, kept_pixels: u64) -> u32 {
    let mut by = 1_u32;
    while u64::from(width / by) * u64::from(height / by) > kept_pixels.max(1) {
        by += 1;
    }
    by
}

/// How light a colour is, weighted the way an eye weighs the three.
fn luma(red: u8, green: u8, blue: u8) -> u8 {
    let weighed = 77 * u32::from(red) + 150 * u32::from(green) + 29 * u32::from(blue);
    u8::try_from(weighed >> 8).unwrap_or(u8::MAX)
}

fn to_usize(value: u32) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

#[cfg(test)]
#[path = "raster_tests.rs"]
mod tests;
