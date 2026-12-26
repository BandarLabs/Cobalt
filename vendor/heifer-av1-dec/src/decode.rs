//! Decoding of frames (AV1 §5.11, §6.10, §7.9–7.13, §7.19–7.20): reads each tile's blocks,
//! predicts them (intra prediction, palettes, intra block copy, or inter prediction from the
//! reference frames, in `inter` and `mc`), adds their residuals, then runs the loop filters
//! (`filter`).

use std::any::Any;
use std::collections::VecDeque;
use std::ops::Range;
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};

use crate::Error;
use crate::cdf_tables::Cdfs;
use crate::frame::{FrameHeader, RestorationType, TxMode, relative_dist};
use crate::predict::{
    self, DC_PRED, IntraBlock, Plane, SMOOTH_H_PRED, SMOOTH_PRED, SMOOTH_V_PRED, Sample,
};
use crate::sequence::SequenceHeader;
use crate::spec_tables::*;
use crate::symbol::{Cdf4, SymbolDecoder};
use crate::tile::{CodedFrame, Tile};
use crate::transform::{self, DCT_DCT, IDTX};

mod ahead;
#[doc(hidden)]
pub mod filter;
mod inter;
mod mc;
mod paint;
mod still;

use inter::{MvStack, NONE};
use paint::{Batch, Cfl, Intra, Op, Painter, Queue, Residual};

/// A decoded picture.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Picture {
    /// Width of the luma plane.
    pub width: u32,
    /// Height of the luma plane.
    pub height: u32,
    /// Bits per sample.
    pub bit_depth: u8,
    /// Chroma has half the luma width.
    pub subsampling_x: bool,
    /// Chroma has half the luma height.
    pub subsampling_y: bool,
    /// Y, then U and V unless the picture is monochrome. Rows are stored one after the other,
    /// without padding; chroma planes are `(width + ss_x) >> ss_x` samples wide.
    pub planes: Vec<Vec<u16>>,
}

/// Decoded planes in their native sample width (`u8` for 8-bit, `u16` for 10/12-bit).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SamplePlanes {
    /// 8-bit samples.
    U8(Vec<Vec<u8>>),
    /// 10-bit or 12-bit samples.
    U16(Vec<Vec<u16>>),
}

/// A decoded picture with planes in their native sample width (`u8` for 8-bit, `u16` otherwise).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativePicture {
    /// Width of the luma plane.
    pub width: u32,
    /// Height of the luma plane.
    pub height: u32,
    /// Bits per sample.
    pub bit_depth: u8,
    /// Chroma has half the luma width.
    pub subsampling_x: bool,
    /// Chroma has half the luma height.
    pub subsampling_y: bool,
    /// Y, then U and V unless the picture is monochrome.
    pub planes: SamplePlanes,
}

impl From<NativePicture> for Picture {
    fn from(pic: NativePicture) -> Self {
        let planes = match pic.planes {
            SamplePlanes::U8(planes) => planes
                .into_iter()
                .map(|p| p.into_iter().map(u16::from).collect())
                .collect(),
            SamplePlanes::U16(planes) => planes,
        };
        Picture {
            width: pic.width,
            height: pic.height,
            bit_depth: pic.bit_depth,
            subsampling_x: pic.subsampling_x,
            subsampling_y: pic.subsampling_y,
            planes,
        }
    }
}

const BLOCK_4X4: usize = 0;
const BLOCK_8X8: usize = 3;
const BLOCK_32X32: usize = 9;
const BLOCK_64X64: usize = 12;
const BLOCK_128X128: usize = 15;
const BLOCK_INVALID: u8 = 22;

const PARTITION_NONE: usize = 0;
const PARTITION_HORZ: usize = 1;
const PARTITION_VERT: usize = 2;
const PARTITION_SPLIT: usize = 3;
const PARTITION_HORZ_A: usize = 4;
const PARTITION_HORZ_B: usize = 5;
const PARTITION_VERT_A: usize = 6;
const PARTITION_VERT_B: usize = 7;
const PARTITION_HORZ_4: usize = 8;
const PARTITION_VERT_4: usize = 9;

const TX_4X4: usize = 0;
const TX_32X32: usize = 3;
const TX_16X32: usize = 9;
const TX_32X16: usize = 10;
const TX_16X64: usize = 17;
const TX_64X16: usize = 18;

const UV_CFL_PRED: u8 = 13;
/// `RefFrame[ 0 ]` of intra blocks, intra block copy included.
const INTRA_FRAME: i8 = 0;
const MAX_VARTX_DEPTH: usize = 2;
const MAX_REF_MV_STACK_SIZE: usize = 8;
const REF_CAT_LEVEL: u32 = 640;
const MV_BORDER: i32 = 128;
const INTRABC_DELAY_PIXELS: i32 = 256;
const MV_INTRABC_CONTEXT: usize = 1;
/// `InterpFilters` of intra block copy: `BILINEAR`.
const BILINEAR: u8 = 3;
const SWITCHABLE: u8 = 4;
const SEG_LVL_ALT_Q: usize = 0;
const SEG_LVL_SKIP: usize = 6;
const TX_CLASS_2D: usize = 0;
const TX_CLASS_HORIZ: usize = 1;
const TX_CLASS_VERT: usize = 2;
/// Levels per row: 32, and 4 that stay 0 so that contexts read past a row without a check.
const LEVEL_STRIDE: usize = 36;
/// Length of the levels: as many as the 11 bits of a [`Place`] reach, and those read after the last.
const LEVELS: usize = 2048 + 2 * LEVEL_STRIDE + 1;

/// Default limit on the pixels of a decoded frame: 2^28 (e.g. 16384×16384).
pub const DEFAULT_MAX_PIXELS: u64 = 1 << 28;

/// Decodes a single frame (intra, or self-contained via a temporary [`Decoder`]), with its film
/// grain. Frames over [`DEFAULT_MAX_PIXELS`] are refused.
pub fn decode_frame(frame: &CodedFrame<'_>) -> Result<Picture, Error> {
    decode_frame_native(frame).map(Picture::from)
}

/// Decodes a single frame into native-width sample planes (`u8` for 8-bit, `u16` for 10/12-bit).
pub fn decode_frame_native(frame: &CodedFrame<'_>) -> Result<NativePicture, Error> {
    if frame.header.is_intra() && frame.header.show_existing_frame.is_none() {
        let out = RefFrame::new(frame, WHOLE);
        let picture = decode_coded(
            frame,
            &Default::default(),
            1,
            DEFAULT_MAX_PIXELS,
            Less::default(),
            &out,
            &mut Spare::default(),
        )?;
        return Ok(with_grain(picture, frame, 1));
    }
    Decoder::new()
        .decode_native(frame)?
        .ok_or(Error::Invalid("frame produced no shown picture"))
}

/// Decodes a sequence of frames (e.g. a layered or inter-predicted temporal unit) and returns
/// the last shown picture with its film grain.
pub fn decode_frames(frames: &[CodedFrame<'_>]) -> Result<Picture, Error> {
    let mut decoder = Decoder::new();
    let mut last = None;
    for frame in frames {
        if let Some(pic) = decoder.decode(frame)? {
            last = Some(pic);
        }
    }
    last.ok_or(Error::Invalid("no frame shown"))
}

/// The output picture of `frame` (§7.18): `picture` with the frame's film grain, if any, added on
/// up to `threads` threads.
fn with_grain(mut picture: NativePicture, frame: &CodedFrame<'_>, threads: usize) -> NativePicture {
    if let Some(grain) = &frame.header.film_grain {
        // MC_IDENTITY is 0.
        let identity = frame.sequence.color.matrix_coefficients == 0;
        match &mut picture.planes {
            SamplePlanes::U8(planes) => crate::film_grain::apply(
                picture.width,
                picture.height,
                picture.bit_depth,
                picture.subsampling_x,
                picture.subsampling_y,
                planes,
                grain,
                identity,
                threads,
            ),
            SamplePlanes::U16(planes) => crate::film_grain::apply(
                picture.width,
                picture.height,
                picture.bit_depth,
                picture.subsampling_x,
                picture.subsampling_y,
                planes,
                grain,
                identity,
                threads,
            ),
        }
    }
    picture
}

/// Decodes the frames of a stream in order, keeping the eight reference slots (§7.20).
#[derive(Default)]
pub struct Decoder {
    references: References,
    /// Threads the tiles and loop filters run on; 0 like 1.
    threads: usize,
    /// Largest frame accepted, in pixels; 0 means [`DEFAULT_MAX_PIXELS`].
    max_pixels: u64,
    less: Less,
    spare: Spare,
}

/// What is left out of an intra frame that no other frame refers to. Reading its blocks needs
/// neither, so that what is there stays exact.
#[derive(Clone, Copy, Default)]
struct Less {
    /// The samples of the chroma planes.
    chroma: bool,
    /// Deblocking, CDEF and loop restoration, and the film grain.
    filters: bool,
}

impl Less {
    /// The same for `frame`, which may need more than others.
    fn of(self, frame: &CodedFrame<'_>) -> Self {
        let header = &frame.header;
        match header.is_intra() && header.refresh_frame_flags == 0 {
            true => self,
            false => Self::default(),
        }
    }
}

/// Memory of the last frames for the next one, which writes all of it: clearing it took as long as a
/// copy of the picture.
#[derive(Default)]
struct Spare {
    /// Those of the last frame that left the reference slots.
    planes: Option<SamplePlanes>,
    /// `FrameState::units`, read only once written.
    units: Vec<Unit>,
}

impl Spare {
    /// `len` units, of any value.
    fn units(&mut self, len: usize) -> Vec<Unit> {
        let units = std::mem::take(&mut self.units);
        if units.len() == len {
            return units;
        }
        drop(units);
        vec![Unit::default(); len]
    }

    /// The memory of a plane for `len` samples, of any value.
    fn plane<S: Sample>(planes: &mut [Vec<S>], plane: usize, len: usize) -> Vec<S> {
        match planes.get_mut(plane).map(std::mem::take) {
            Some(mut samples) if samples.capacity() >= len => {
                samples.resize(len, S::ZERO);
                samples
            }
            _ => vec![S::ZERO; len],
        }
    }
}

impl Decoder {
    /// A decoder with empty reference slots, on one thread.
    pub fn new() -> Self {
        Self::default()
    }

    /// Decodes tiles and runs the loop filters on up to `threads` threads; `0` uses all available cores. The
    /// pictures are the same with any number of threads.
    pub fn with_threads(mut self, threads: usize) -> Self {
        self.threads = if threads == 0 {
            std::thread::available_parallelism().map_or(1, |n| n.get())
        } else {
            threads
        };
        self
    }

    /// Refuses frames of more than `max_pixels` pixels; `0` means [`DEFAULT_MAX_PIXELS`]. The
    /// frame header allows 65536×65536, tens of gigabytes of decoder state.
    pub fn with_max_pixels(mut self, max_pixels: u64) -> Self {
        self.max_pixels = max_pixels;
        self
    }

    /// Makes luma alone of an intra frame that no other frame refers to. Its picture is that of a
    /// monochrome one.
    pub fn with_luma_alone(mut self, alone: bool) -> Self {
        self.less.chroma = alone;
        self
    }

    /// Leaves out the filters, which only smooth, and the grain, of an intra frame that no other
    /// frame refers to: for a picture that is made much smaller.
    pub fn without_filters(mut self, without: bool) -> Self {
        self.less.filters = without;
        self
    }

    /// Decodes `frame`, one of the frames of [`frames`](crate::frames) in order, and returns its
    /// picture, with its film grain, when the frame is shown. Reference frames keep the picture
    /// without grain, as the specification requires.
    pub fn decode(&mut self, frame: &CodedFrame<'_>) -> Result<Option<Picture>, Error> {
        Ok(self.decode_native(frame)?.map(Picture::from))
    }

    /// Decodes `frame` into native-width sample planes (`u8` for 8-bit, `u16` for 10/12-bit).
    pub fn decode_native(
        &mut self,
        frame: &CodedFrame<'_>,
    ) -> Result<Option<NativePicture>, Error> {
        let fh = &frame.header;
        let threads = ahead::threads(frame, self.threads);
        if threads > 1 && !fh.is_intra() && fh.show_existing_frame.is_none() {
            let mut shown = None;
            self.decode_on(threads, 1, std::slice::from_ref(frame), |p| shown = p)?;
            return Ok(shown);
        }
        self.references.enter(frame);
        let mut own = None;
        let current = match fh.show_existing_frame {
            Some(idx) => self.references.existing(idx)?,
            None => {
                let current = Arc::new(RefFrame::new(frame, WHOLE));
                let slots = &self.references.slots;
                let threads = self.threads.max(1);
                let (max_pixels, less) = (self.max_pixels(), self.less.of(frame));
                let spare = &mut self.spare;
                let picture =
                    decode_coded(frame, slots, threads, max_pixels, less, &current, spare)?;
                if fh.refresh_frame_flags == 0 {
                    own = Some(picture);
                } else {
                    let _ = current.bands[0].set(picture.planes);
                }
                current
            }
        };
        // Frames decoded on several threads are not kept in this form.
        let old = self.references.refresh(frame, &current);
        self.spare.planes = old.filter(|_| self.threads <= 1);
        if !fh.show_frame {
            return Ok(None);
        }
        let picture = match own {
            Some(picture) => picture,
            None => RefFrame::picture(current).ok_or(MISSING)?,
        };
        if self.less.of(frame).filters {
            return Ok(Some(picture));
        }
        Ok(Some(with_grain(picture, frame, self.threads)))
    }

    fn max_pixels(&self) -> u64 {
        if self.max_pixels == 0 {
            DEFAULT_MAX_PIXELS
        } else {
            self.max_pixels
        }
    }
}

/// What the frames decoded so far leave to the next one.
#[derive(Default, Clone)]
struct References {
    slots: [Option<Arc<RefFrame>>; 8],
    /// Sequence header of the last decoded frame: the slots were filled under it.
    sequence: Option<SequenceHeader>,
}

impl References {
    /// Empties the slots that `frame`, about to be decoded, cannot refer to.
    fn enter(&mut self, frame: &CodedFrame<'_>) {
        // A new sequence header starts a new coded video sequence (§7.5): earlier pictures may
        // have another plane count or subsampling, and predicting from them read out of bounds.
        if self.sequence.as_ref() != Some(&frame.sequence) {
            self.slots = Default::default();
            self.sequence = Some(frame.sequence.clone());
        }
        // Drop slots invalidated by a shown key frame reset, `mark_ref_frames()`, or
        // `ref_order_hint[]` mismatch in `error_resilient_mode` before looking up references.
        for (i, slot) in self.slots.iter_mut().enumerate() {
            if frame.header.invalidated_slots >> i & 1 == 1 {
                *slot = None;
            }
        }
    }

    /// The frame that `show_existing_frame` shows.
    fn existing(&self, idx: u8) -> Result<Arc<RefFrame>, Error> {
        self.slots[usize::from(idx)]
            .clone()
            .ok_or(Error::Invalid("shows an empty reference slot"))
    }

    /// The reference frame update process (§7.20), `current` being what `frame` decodes to. Returns the
    /// planes of a frame that nothing refers to any more.
    fn refresh(&mut self, frame: &CodedFrame<'_>, current: &Arc<RefFrame>) -> Option<SamplePlanes> {
        let still = frame.sequence.reduced_still_picture_header;
        let mut spare = None;
        for (i, slot) in self.slots.iter_mut().enumerate() {
            // With this header, no frame refers to another.
            if !still && frame.header.refresh_frame_flags >> i & 1 == 1 {
                let old = slot.replace(current.clone()).and_then(Arc::into_inner);
                if let Some(mut old) = old.filter(|old| old.band_log2 == WHOLE) {
                    spare = old.bands[0].take().or(spare);
                }
            }
        }
        spare
    }
}

/// Never reported: what a frame needs of others is there before it is decoded.
const MISSING: Error = Error::Invalid("reference to a frame not decoded");

/// What a decoded frame leaves in a reference slot: its headers at once, then the rest as it is
/// decoded.
struct RefFrame {
    /// `LrFrame`, in bands of 2 to the power of `band_log2` rows of luma.
    bands: Vec<OnceLock<SamplePlanes>>,
    band_log2: u32,
    /// Samples per row of luma. All the bands but the first start with a row that is not theirs.
    stride: usize,
    /// Those bands together, once a frame of another size needs them.
    whole: OnceLock<Option<SamplePlanes>>,
    bit_depth: u8,
    subsampling: (bool, bool),
    /// The CDFs at the end of the frame (`save_cdfs()`), which reading the symbols of others needs.
    cdfs: OnceLock<Box<Cdfs>>,
    /// `SavedSegmentIds`: empty when they are all 0.
    segment_ids: OnceLock<Arc<Vec<u8>>>,
    /// `SavedMvs` and `SavedRefFrames` of the odd rows and columns, the only ones read. Each of these
    /// is for 64 rows of samples, and is only there in the frames that may be projected.
    saved_mvs: Vec<OnceLock<Vec<SavedMvs>>>,
    /// `RefUpscaledWidth`, `RefFrameHeight`, `RefMiRows` and `RefMiCols`.
    upscaled_width: u32,
    frame_height: u32,
    mi_rows: usize,
    mi_cols: usize,
    /// `RefFrameType` is `KEY_FRAME` or `INTRA_ONLY_FRAME`.
    intra: bool,
    /// `SavedOrderHints`.
    order_hints: [u32; 8],
}

/// Units of 8×8 samples next to each other whose block keeps a motion vector.
struct SavedMvs {
    /// Their row in the 64 rows of samples.
    row: u8,
    /// Their columns.
    start: u16,
    end: u16,
    mv: [i16; 2],
    ref_frame: u8,
}

/// The `band_log2` of a frame in one band.
const WHOLE: u32 = 31;

impl RefFrame {
    fn new(frame: &CodedFrame<'_>, band_log2: u32) -> Self {
        let fh = &frame.header;
        let mut order_hints = fh.order_hints;
        order_hints[0] = fh.order_hint;
        Self {
            bands: (0..fh.frame_height.div_ceil(1 << band_log2))
                .map(|_| OnceLock::new())
                .collect(),
            band_log2,
            stride: if band_log2 == WHOLE {
                fh.upscaled_width as usize
            } else {
                fh.upscaled_width.next_multiple_of(128) as usize
            },
            whole: OnceLock::new(),
            bit_depth: frame.sequence.color.bit_depth,
            subsampling: (
                frame.sequence.color.subsampling_x,
                frame.sequence.color.subsampling_y,
            ),
            cdfs: OnceLock::new(),
            segment_ids: OnceLock::new(),
            saved_mvs: (0..fh.mi_rows.div_ceil(16))
                .map(|_| OnceLock::new())
                .collect(),
            upscaled_width: fh.upscaled_width,
            frame_height: fh.frame_height,
            mi_rows: fh.mi_rows as usize,
            mi_cols: fh.mi_cols as usize,
            intra: fh.is_intra(),
            order_hints,
        }
    }

    /// The samples of the whole frame, if all are there.
    fn whole(&self) -> Option<&SamplePlanes> {
        if self.band_log2 == WHOLE {
            return self.bands.first()?.get();
        }
        self.whole.get_or_init(|| self.join()).as_ref()
    }

    /// The width and the stride of a plane, then its height and how many of its rows a band has.
    fn plane_size(&self, plane: usize) -> [usize; 4] {
        let (sx, sy) = match plane {
            0 => (0, 0),
            _ => (self.subsampling.0.into(), self.subsampling.1.into()),
        };
        let rows = (1 << self.band_log2) >> sy;
        let (w, h) = (self.upscaled_width as usize, self.frame_height as usize);
        [
            (w + sx) >> sx,
            (self.stride + sx) >> sx,
            (h + sy) >> sy,
            rows,
        ]
    }

    fn join(&self) -> Option<SamplePlanes> {
        fn join<S: Sample>(frame: &RefFrame) -> Option<SamplePlanes> {
            let bands = frame.bands.iter().map(|b| S::planes(b.get()?));
            let bands: Vec<_> = bands.collect::<Option<_>>()?;
            let planes = (0..bands.first()?.len()).map(|plane| {
                let [w, stride, h, rows] = frame.plane_size(plane);
                let mut out = Vec::with_capacity(w * h);
                for (i, band) in bands.iter().enumerate() {
                    let band = band[plane].chunks(stride).skip(usize::from(i > 0));
                    for row in band.take(rows.min(h - i * rows)) {
                        out.extend_from_slice(&row[..w]);
                    }
                }
                out
            });
            Some(S::into_sample_planes(planes.collect()))
        }
        match self.bands.first()?.get()? {
            SamplePlanes::U8(_) => join::<u8>(self),
            SamplePlanes::U16(_) => join::<u16>(self),
        }
    }

    /// Gives the samples of the frame to those that wait for them.
    fn publish(&self, picture: &NativePicture) {
        fn cut<S: Sample>(frame: &RefFrame, planes: &[Vec<S>], band: usize) -> SamplePlanes {
            let planes = planes.iter().enumerate().map(|(plane, samples)| {
                let [w, stride, h, rows] = frame.plane_size(plane);
                let first = band * rows;
                let mut out = vec![S::ZERO; if band > 0 { stride } else { 0 }];
                for row in samples[first * w..h.min(first + rows) * w].chunks(w) {
                    out.extend_from_slice(row);
                    out.resize(out.len() + stride - w, S::ZERO);
                }
                out
            });
            S::into_sample_planes(planes.collect())
        }
        for (i, band) in self.bands.iter().enumerate() {
            let _ = band.set(match &picture.planes {
                SamplePlanes::U8(planes) => cut(self, planes, i),
                SamplePlanes::U16(planes) => cut(self, planes, i),
            });
        }
    }

    /// The picture of `frame`, all decoded.
    fn picture(mut frame: Arc<Self>) -> Option<NativePicture> {
        let alone = Arc::get_mut(&mut frame).and_then(|frame| match &mut frame.bands[..] {
            [band, ..] if frame.band_log2 == WHOLE => band.take(),
            _ => None,
        });
        let planes = match alone {
            Some(planes) => planes,
            None if frame.band_log2 == WHOLE => frame.bands.first()?.get()?.clone(),
            None => frame.join()?,
        };
        Some(NativePicture {
            width: frame.upscaled_width,
            height: frame.frame_height,
            bit_depth: frame.bit_depth,
            subsampling_x: frame.subsampling.0,
            subsampling_y: frame.subsampling.1,
            planes,
        })
    }
}

/// Decodes a frame (not a shown existing one), given the reference slots: its picture and, in
/// `out`, its symbols.
fn decode_coded(
    frame: &CodedFrame<'_>,
    slots: &[Option<Arc<RefFrame>>; 8],
    threads: usize,
    max_pixels: u64,
    less: Less,
    out: &RefFrame,
    spare: &mut Spare,
) -> Result<NativePicture, Error> {
    if frame.sequence.color.bit_depth == 8 {
        decode_coded_typed::<u8>(frame, slots, threads, max_pixels, less, out, spare)
    } else {
        decode_coded_typed::<u16>(frame, slots, threads, max_pixels, less, out, spare)
    }
}

/// The state of a frame before its tiles, given the reference slots: they have the symbols it needs.
/// Unless it is `whole`, it has no memory for what the blocks leave.
fn begin<'h, S: Sample>(
    frame: &'h CodedFrame<'_>,
    slots: &[Option<Arc<RefFrame>>; 8],
    max_pixels: u64,
    alloc_planes: bool,
    whole: bool,
    spare: &mut Spare,
) -> Result<Box<FrameState<'h, S>>, Error> {
    let (seq, fh) = (&frame.sequence, &frame.header);
    if u64::from(fh.upscaled_width) * u64::from(fh.frame_height) > max_pixels {
        return Err(Error::Unsupported("frame larger than the pixel limit"));
    }
    let cdfs = match fh.primary_ref_frame {
        Some(p) => {
            // load_cdfs()
            let slot = slots[usize::from(fh.ref_frame_idx[usize::from(p)])].as_ref();
            let slot = slot.ok_or(Error::Invalid("reference to an empty slot"))?;
            let mut cdfs = slot.cdfs.get().ok_or(MISSING)?.clone();
            cdfs.clear_counters();
            cdfs
        }
        None => Cdfs::new(match fh.quantization.base_q_idx {
            0..=20 => 0,
            21..=60 => 1,
            61..=120 => 2,
            _ => 3,
        }),
    };
    let area = |units: u32| 0..if whole { units as usize } else { 0 };
    let (rows, cols) = (area(fh.mi_rows), area(fh.mi_cols));
    let mut f = Box::new(FrameState::<S>::with_area(
        seq,
        fh,
        cdfs.into(),
        rows,
        cols,
        alloc_planes,
        false,
        spare,
    ));
    if !fh.is_intra() {
        for (i, &idx) in fh.ref_frame_idx.iter().enumerate() {
            let slot = slots[usize::from(idx)].clone();
            f.refs[i + 1] = Some(slot.ok_or(Error::Invalid("reference to an empty slot"))?);
        }
    }
    if let Some(p) = fh.primary_ref_frame {
        // load_previous_segment_ids()
        let prev = f.refs[usize::from(p) + 1].clone();
        if let Some(prev) = prev
            .filter(|r| fh.segmentation.enabled && r.mi_rows == f.mi_rows && r.mi_cols == f.mi_cols)
        {
            f.prev_segment_ids = prev.segment_ids.get().ok_or(MISSING)?.clone();
        }
    }
    if fh.use_ref_frame_mvs {
        f.motion_field = Arc::new(f.motion_field_estimation());
    }
    Ok(f)
}

/// Whether the frame keeps the CDFs of tile `num`: the exit process for the symbol decoder keeps
/// those of one.
fn keeps_cdfs(fh: &FrameHeader, num: usize) -> bool {
    num == fh.tile_info.context_update_tile_id as usize && !fh.disable_frame_end_update_cdf
}

fn decode_coded_typed<S: Sample>(
    frame: &CodedFrame<'_>,
    slots: &[Option<Arc<RefFrame>>; 8],
    threads: usize,
    max_pixels: u64,
    less: Less,
    out: &RefFrame,
    spare: &mut Spare,
) -> Result<NativePicture, Error> {
    let fh = &frame.header;
    let count = still::threads(frame, threads);
    if count > 1 {
        return still::decode::<S>(frame, slots, count, max_pixels, out);
    }
    let info = &fh.tile_info;
    if frame.tiles.len() != info.rows as usize * info.cols as usize {
        // Nothing writes the missing tiles.
        *spare = Spare::default();
    }
    let mut f = begin::<S>(frame, slots, max_pixels, true, true, spare)?;
    let mut saved = None;
    f.luma_alone = less.chroma;
    // One painter for all the tiles: clearing its buffers for each costs more than small tiles take
    // to decode.
    let mut paint = Painter::new(f.bit_depth, (f.sub_x, f.sub_y));
    for (num, tile) in frame.tiles.iter().enumerate() {
        let cdfs;
        (f, cdfs, paint) = TileDecoder::new(f, tile, paint)?.decode()?;
        if keeps_cdfs(fh, num) {
            saved = Some(cdfs);
        }
    }
    f.save_symbols(out, saved);
    spare.units = std::mem::take(&mut f.units);
    if less.chroma {
        // From here on it is as if there had never been more.
        f.planes.truncate(1);
        f.num_planes = 1;
        f.lr_units[1..].fill(Vec::new());
    }
    if !less.filters {
        f.apply_filters(1);
    } else if fh.upscaled_width != fh.frame_width {
        f.upscale(&[], 1);
    }
    Ok(f.picture())
}

/// Copies `rows` × `cols` of `src` to `dst`, each given as (stride, first row, first column).
fn copy_rect<T: Copy>(
    dst: &mut [T],
    (dst_stride, dst_row, dst_col): (usize, usize, usize),
    src: &[T],
    (src_stride, src_row, src_col): (usize, usize, usize),
    rows: &std::ops::Range<usize>,
    cols: &std::ops::Range<usize>,
) {
    for row in rows.clone() {
        let d = (row - dst_row) * dst_stride + cols.start - dst_col;
        let s = (row - src_row) * src_stride + cols.start - src_col;
        dst[d..d + cols.len()].copy_from_slice(&src[s..s + cols.len()]);
    }
}

/// State shared by the tiles of a frame: the reconstructed planes and what blocks leave behind
/// for their neighbours, per 4×4 luma unit (`MiRow`, `MiCol`).
struct FrameState<'h, S: Sample = u16> {
    seq: &'h SequenceHeader,
    fh: &'h FrameHeader,
    /// The CDFs every tile starts from.
    cdfs: Arc<Cdfs>,
    sub_x: usize,
    sub_y: usize,
    num_planes: usize,
    /// The chroma is read, as the luma after it needs that, but its samples are not made.
    luma_alone: bool,
    bit_depth: u32,
    mi_rows: usize,
    mi_cols: usize,
    /// First unit the arrays and planes cover: not 0 in the state of one tile.
    mi_row0: usize,
    mi_col0: usize,
    /// `MiRowEnd` and `MiColEnd` of the tile in the state of one tile, else `MiRows`, `MiCols`.
    mi_row_end: usize,
    mi_col_end: usize,
    /// Row stride of the per-unit arrays, which cover whole superblocks.
    mi_stride: usize,
    /// The rows that the arrays indexed by `near()` have, less 1, or `usize::MAX` if they have all.
    near_mask: usize,
    /// The same for the other arrays: a tile whose rows are merged one by one has only the last.
    mi_mask: usize,
    planes: Vec<Plane<S>>,
    /// Indexed by `near()`, like `uv_modes`, `mi_sizes`, `tx_sizes` and `tx_types`.
    y_modes: Vec<u8>,
    uv_modes: Vec<u8>,
    mi_sizes: Vec<u8>,
    skips: Vec<bool>,
    segment_ids: Vec<u8>,
    /// `InterTxSizes`.
    tx_sizes: Vec<u8>,
    is_inters: Vec<bool>,
    skip_modes: Vec<bool>,
    /// What the blocks of inter frames, and of those with intra block copy, leave.
    units: Vec<Unit>,
    /// The reference frames, indexed by `LAST_FRAME`…`ALTREF_FRAME`.
    refs: [Option<Arc<RefFrame>>; 8],
    /// `PrevSegmentIds`: empty when they are all 0.
    prev_segment_ids: Arc<Vec<u8>>,
    motion_field: Arc<MotionField>,
    tx_types: Vec<u8>,
    /// `cdef_idx` per 64×64 block.
    cdef_idx: Vec<i8>,
    /// The [`filter::block_levels`] of the blocks: empty when the whole frame has the same.
    lf_levels: Vec<[u8; 4]>,
    /// `LoopfilterTxSizes` per 4×4 unit of luma, then of chroma where V has those of U, `mi_stride`
    /// units per row.
    lf_sizes: [Vec<u8>; 2],
    /// Loop restoration units of each plane, row after row. Empty in the state of one tile
    /// decoded on its own, which logs its units in `lr_written` instead.
    lr_units: [Vec<LrUnit>; 3],
    /// `(plane, index in lr_units, unit)` read by a tile decoded on its own, for `merge()`.
    lr_written: Vec<(usize, usize, LrUnit)>,
}

/// The motion field estimation process (§7.9), 64 rows of samples at a time: a projection stays in
/// them.
#[derive(Default)]
struct MotionField {
    /// In the order they are made: the last one wins.
    projections: Vec<Projection>,
    /// The motion vectors that `MotionFieldMvs` are projections of, and the distance between the
    /// frames of each. `mi_cols >> 1` entries per row.
    rows: Vec<OnceLock<FieldRows>>,
}

type FieldRows = Vec<FieldMv>;

/// An entry of the motion field in one word: a motion vector of `SavedMvs`, 13 bits for its row and
/// for its column, then the distance. 0 for none.
type FieldMv = u32;

fn field_mv(mv: [i16; 2], ref_offset: u8) -> FieldMv {
    let [row, col] = mv.map(|v| u32::from(v as u16 & 0x1FFF));
    row | col << 13 | u32::from(ref_offset) << 26
}

/// The reverse of [`field_mv`].
#[inline(always)]
fn unpack_field_mv(v: FieldMv) -> ([i16; 2], u8) {
    let signed = |shift: u32| ((v << shift) as i32 >> 19) as i16;
    ([signed(19), signed(6)], (v >> 26) as u8)
}

impl MotionField {
    /// Whether the motion vectors that the rows of units `rows` need are read.
    fn ready(&self, rows: Range<usize>) -> bool {
        let rows = rows.start / 16..rows.end.div_ceil(16);
        self.projections.iter().all(|p| {
            let saved = p.from.saved_mvs.iter().take(rows.end).skip(rows.start);
            saved.into_iter().all(|row| row.get().is_some())
        })
    }

    /// Makes the rows `at`, unless they are.
    fn make(&self, at: usize, fh: &FrameHeader) {
        self.rows[at].get_or_init(|| self.project(at, fh));
    }

    /// The projection process (§7.9.2) of the 64 rows of samples `at`.
    fn project(&self, at: usize, fh: &FrameHeader) -> FieldRows {
        let w8 = fh.mi_cols as usize >> 1;
        let h8 = (fh.mi_rows as usize >> 1).min(8 * (at + 1)) - 8 * at;
        let mut motion_field = vec![0; w8 * h8];
        for projection in &self.projections {
            let &Projection {
                ref from,
                ref_to_cur,
                dst_sign,
                ref_offsets,
            } = projection;
            let offset8 = |delta: i32| (dst_sign * (delta / 64)) as isize;
            // Neighbours often have the same motion vector.
            let mut last = (0, [0; 2]);
            // `ready()`
            let saved = from.saved_mvs[at].get().map_or(&[][..], |saved| saved);
            for &SavedMvs {
                row,
                start,
                end,
                mv,
                ref_frame,
            } in saved
            {
                let (start, end) = (usize::from(start), usize::from(end));
                let ref_offset = ref_offsets[usize::from(ref_frame & 7)];
                if ref_offset == 0 {
                    continue;
                }
                let entry = field_mv(mv, ref_offset);
                if last.0 != entry {
                    let proj = mv_projection(mv, ref_to_cur * dst_sign, ref_offset);
                    last = (entry, proj.map(offset8));
                }
                let [dy, dx] = last.1;
                // The row stays in its 64×64 block (MAX_OFFSET_HEIGHT is 0), and the column at
                // most MAX_OFFSET_WIDTH (8) out of it.
                let py = row as isize + dy;
                if !(0..h8 as isize).contains(&py) {
                    continue;
                }
                let out = &mut motion_field[py as usize * w8..][..w8];
                if dx.abs() <= 8 {
                    let at = |x8: usize| (x8 as isize + dx).clamp(0, w8 as isize) as usize;
                    out[at(start)..at(end)].fill(entry);
                    continue;
                }
                for x8 in start as isize..end as isize {
                    let px = x8 + dx;
                    let base = x8 & !7;
                    if (0..w8 as isize).contains(&px) && (base - 8..base + 16).contains(&px) {
                        out[px as usize] = entry;
                    }
                }
            }
        }
        motion_field
    }
}

/// The projection process (§7.9.2) of the motion vectors of a reference frame.
struct Projection {
    from: Arc<RefFrame>,
    ref_to_cur: i32,
    dst_sign: i32,
    /// Per `MfRefFrames`: the distance to its frame, 0 if it is not used.
    ref_offsets: [u8; 8],
}

/// What a block leaves for others in each of its 4×4 units, where it may be an inter block.
#[derive(Clone, Copy, Default)]
struct Unit {
    /// `Mvs`, row then column, in 1/8 samples.
    mvs: [[i16; 2]; 2],
    /// `RefFrames`.
    refs: [i8; 2],
    /// `YModes` and `MiSizes`.
    mode: u8,
    size: u8,
    /// `InterpFilters`.
    filters: [u8; 2],
    comp_group_idx: u8,
    compound_idx: u8,
}

/// [`predict::fill_rect`], with the unit in memory: inlined, it is written field by field.
#[inline(never)]
fn fill_units(units: &mut [Unit], start: usize, stride: usize, size: (usize, usize), unit: &Unit) {
    predict::fill_rect(units, start, stride, size, *unit);
}

impl Unit {
    fn mv(&self, list: usize) -> [i32; 2] {
        self.mvs[list].map(i32::from)
    }
}

/// `LrType`, `LrWiener`, `LrSgrSet` and `LrSgrXqd` of a loop restoration unit.
#[derive(Debug, Clone, Copy, Default)]
struct LrUnit {
    /// `RESTORE_NONE` (0), `RESTORE_WIENER` (1) or `RESTORE_SGRPROJ` (2).
    kind: u8,
    wiener: [[i32; 3]; 2],
    sgr_set: u8,
    sgr_xqd: [i32; 2],
}

#[allow(clippy::too_many_arguments)] // The format, the area, then memory to use again.
fn alloc_area_planes<S: Sample>(
    num_planes: usize,
    sub_x: usize,
    sub_y: usize,
    mi_stride: usize,
    rows: usize,
    area_rows: &std::ops::Range<usize>,
    area_cols: &std::ops::Range<usize>,
    spare: Option<SamplePlanes>,
) -> Vec<Plane<S>> {
    let spare: Option<Box<dyn Any>> = spare.map(|planes| match planes {
        SamplePlanes::U8(planes) => Box::new(planes) as _,
        SamplePlanes::U16(planes) => Box::new(planes) as _,
    });
    // Those of another sample width are of no use.
    let mut spare: Vec<Vec<S>> = spare
        .and_then(|planes| planes.downcast().ok())
        .map_or_else(Vec::new, |planes| *planes);
    (0..num_planes)
        .map(|p| {
            let (sx, sy) = if p == 0 { (0, 0) } else { (sub_x, sub_y) };
            let stride = (mi_stride * 4) >> sx;
            Plane {
                data: Spare::plane(&mut spare, p, stride * ((rows * 4) >> sy)),
                stride,
                x0: (area_cols.start * 4) >> sx,
                y0: (area_rows.start * 4) >> sy,
            }
        })
        .collect()
}

impl<'h, S: Sample> FrameState<'h, S> {
    /// The state of the units `rows` × `cols`, rounded up to whole 128×128 superblocks. If it
    /// `rolls`, it only has room for two rows of superblocks, one after the other, but for the
    /// planes: see `start_row()`.
    #[allow(clippy::too_many_arguments)] // The frame, the area, then how to keep it.
    fn with_area(
        seq: &'h SequenceHeader,
        fh: &'h FrameHeader,
        cdfs: Arc<Cdfs>,
        area_rows: std::ops::Range<usize>,
        area_cols: std::ops::Range<usize>,
        alloc_planes: bool,
        rolls: bool,
        spare: &mut Spare,
    ) -> Self {
        let (mi_rows, mi_cols) = (fh.mi_rows as usize, fh.mi_cols as usize);
        let mi_stride = area_cols.len().next_multiple_of(32);
        let rows = area_rows.len().next_multiple_of(32);
        let num_planes = if seq.color.monochrome { 1 } else { 3 };
        let (sub_x, sub_y) = (
            usize::from(seq.color.subsampling_x),
            usize::from(seq.color.subsampling_y),
        );
        let planes = if alloc_planes {
            // Without inter prediction, what is written at once has 64 samples at most: a narrower
            // plane often has the stride of the picture, which picture() then does not copy.
            let stride = if fh.is_intra() && !fh.allow_intrabc {
                area_cols.len().next_multiple_of(16)
            } else {
                mi_stride
            };
            alloc_area_planes(
                num_planes,
                sub_x,
                sub_y,
                stride,
                rows,
                &area_rows,
                &area_cols,
                spare.planes.take(),
            )
        } else {
            Vec::new()
        };
        let units = mi_stride * rows;
        let (inter_units, near_mask) = if fh.is_intra() && !fh.allow_intrabc {
            (0, if seq.use_128x128_superblock { 63 } else { 31 })
        } else {
            (units, usize::MAX)
        };
        let near_units = units.min(mi_stride.saturating_mul(near_mask.saturating_add(1)));
        let (units, rows, mi_mask) = if rolls && near_mask != usize::MAX {
            (near_units, near_units / mi_stride, near_mask)
        } else {
            (units, rows, usize::MAX)
        };
        // `units` has the sizes and the modes otherwise.
        let intra_units = if inter_units == 0 { near_units } else { 0 };
        let chroma_units = units >> sub_y;
        let level_units = if filter::same_levels(fh) { 0 } else { units };
        let mut f = Self {
            seq,
            fh,
            cdfs,
            sub_x,
            sub_y,
            num_planes,
            luma_alone: false,
            bit_depth: u32::from(seq.color.bit_depth),
            mi_rows,
            mi_cols,
            mi_row0: area_rows.start,
            mi_col0: area_cols.start,
            mi_row_end: area_rows.end,
            mi_col_end: area_cols.end,
            mi_stride,
            near_mask,
            mi_mask,
            planes,
            y_modes: vec![0; intra_units],
            uv_modes: vec![0; near_units],
            mi_sizes: vec![0; intra_units],
            skips: vec![false; units],
            segment_ids: vec![0; units],
            tx_sizes: vec![0; near_units],
            is_inters: vec![false; inter_units],
            skip_modes: vec![false; inter_units],
            units: spare.units(inter_units),
            refs: Default::default(),
            prev_segment_ids: Arc::default(),
            motion_field: Arc::default(),
            tx_types: vec![0; near_units],
            cdef_idx: vec![-1; (mi_stride / 16) * (rows / 16)],
            lf_levels: vec![[0; 4]; level_units],
            lf_sizes: [units, chroma_units].map(|units| vec![0; units]),
            lr_units: Default::default(),
            lr_written: Vec::new(),
        };
        for plane in 0..num_planes {
            if fh.restoration.types[plane] != RestorationType::None {
                let (rows, cols) = f.lr_unit_counts(plane);
                f.lr_units[plane] = vec![LrUnit::default(); rows * cols];
            }
        }
        f
    }

    /// The state of some rows, with memory only for what `merge_filter_only()` gives them.
    fn for_row_merge(
        seq: &'h SequenceHeader,
        fh: &'h FrameHeader,
        cdfs: Arc<Cdfs>,
        area_rows: std::ops::Range<usize>,
        area_cols: std::ops::Range<usize>,
    ) -> Self {
        let (mi_rows, mi_cols) = (fh.mi_rows as usize, fh.mi_cols as usize);
        let mi_stride = area_cols.len().next_multiple_of(32);
        let rows = area_rows.len().next_multiple_of(16);
        let num_planes = if seq.color.monochrome { 1 } else { 3 };
        let (sub_x, sub_y) = (
            usize::from(seq.color.subsampling_x),
            usize::from(seq.color.subsampling_y),
        );
        let units = mi_stride * rows;
        let chroma_units = units >> sub_y;
        let level_units = if filter::same_levels(fh) { 0 } else { units };
        Self {
            seq,
            fh,
            cdfs,
            sub_x,
            sub_y,
            num_planes,
            luma_alone: false,
            bit_depth: u32::from(seq.color.bit_depth),
            mi_rows,
            mi_cols,
            mi_row0: area_rows.start,
            mi_col0: area_cols.start,
            mi_row_end: area_rows.end,
            mi_col_end: area_cols.end,
            mi_stride,
            near_mask: usize::MAX,
            mi_mask: usize::MAX,
            planes: Vec::new(),
            y_modes: Vec::new(),
            uv_modes: Vec::new(),
            mi_sizes: Vec::new(),
            skips: vec![false; units],
            segment_ids: Vec::new(),
            tx_sizes: Vec::new(),
            is_inters: Vec::new(),
            skip_modes: Vec::new(),
            units: Vec::new(),
            refs: Default::default(),
            prev_segment_ids: Arc::default(),
            motion_field: Arc::default(),
            tx_types: Vec::new(),
            cdef_idx: vec![-1; (mi_stride / 16) * (rows / 16)],
            lf_levels: vec![[0; 4]; level_units],
            lf_sizes: [units, chroma_units].map(|units| vec![0; units]),
            lr_units: Default::default(),
            lr_written: Vec::new(),
        }
    }

    /// Merges only what the deblocking of intra frames and CDEF read, of the rows of this state.
    fn merge_filter_only(&mut self, t: &Self) {
        let rows = t.mi_row0.max(self.mi_row0)..t.mi_row_end.min(self.mi_row_end);
        let cols = t.mi_col0..t.mi_col_end;
        // The rows are together in `t` even if it rolls: they are of one row of superblocks.
        let row0 = rows.start - ((rows.start - t.mi_row0) & t.mi_mask);
        let (dst, src) = (
            (self.mi_stride, self.mi_row0, self.mi_col0),
            (t.mi_stride, row0, t.mi_col0),
        );
        copy_rect(&mut self.skips, dst, &t.skips, src, &rows, &cols);
        if !filter::same_levels(self.fh) {
            copy_rect(&mut self.lf_levels, dst, &t.lf_levels, src, &rows, &cols);
        }
        let scaled = |r: &std::ops::Range<usize>, n: usize| r.start / n..r.end.div_ceil(n);
        for plane in 0..self.num_planes.min(2) {
            let (sx, sy) = self.sub(plane);
            copy_rect(
                &mut self.lf_sizes[plane],
                (self.mi_stride, self.mi_row0 >> sy, self.mi_col0 >> sx),
                &t.lf_sizes[plane],
                (t.mi_stride, row0 >> sy, t.mi_col0 >> sx),
                &scaled(&rows, 1 << sy),
                &scaled(&cols, 1 << sx),
            );
        }
        copy_rect(
            &mut self.cdef_idx,
            (self.mi_stride / 16, self.mi_row0 / 16, self.mi_col0 / 16),
            &t.cdef_idx,
            (t.mi_stride / 16, row0 / 16, t.mi_col0 / 16),
            &scaled(&rows, 16),
            &scaled(&cols, 16),
        );
    }

    fn sub(&self, plane: usize) -> (usize, usize) {
        if plane > 0 {
            (self.sub_x, self.sub_y)
        } else {
            (0, 0)
        }
    }

    /// `unitRows` and `unitCols` of a plane (`count_units_in_frame()`).
    fn lr_unit_counts(&self, plane: usize) -> (usize, usize) {
        let (sx, sy) = self.sub(plane);
        let unit = usize::from(self.fh.restoration.unit_size[plane]);
        let count = |size: usize| ((size + (unit >> 1)) / unit).max(1);
        (
            count(round2(self.fh.frame_height as i32, sy as u32) as usize),
            count(round2(self.fh.upscaled_width as i32, sx as u32) as usize),
        )
    }

    fn mi(&self, row: usize, col: usize) -> usize {
        ((row - self.mi_row0) & self.mi_mask) * self.mi_stride + col - self.mi_col0
    }

    /// Like `mi()`, in the arrays that only the next blocks read. An intra frame reads no further
    /// than the row above the block: these arrays then have two rows of superblocks in turn. An
    /// inter frame, or intra block copy, has them whole, and both indexes are the same.
    fn near(&self, row: usize, col: usize) -> usize {
        ((row - self.mi_row0) & self.near_mask) * self.mi_stride + col - self.mi_col0
    }

    /// `MiSizes` of a unit.
    #[inline(always)]
    fn mi_size(&self, at: usize) -> usize {
        match self.units.is_empty() {
            true => self.mi_sizes[at].into(),
            false => self.units[at].size.into(),
        }
    }

    /// `YModes` of a unit.
    #[inline(always)]
    fn y_mode(&self, at: usize) -> u8 {
        match self.units.is_empty() {
            true => self.y_modes[at],
            false => self.units[at].mode,
        }
    }

    /// `IsInters` of a unit.
    #[inline(always)]
    fn is_inter(&self, at: usize) -> bool {
        match self.fh.is_intra() {
            // Block copies are from `INTRA_FRAME`.
            true => self.is_inters.get(at).is_some_and(|&inter| inter),
            false => self.units[at].refs[0] > INTRA_FRAME,
        }
    }

    /// An empty state for a tile: see `with_area()`.
    fn tile_state(&self, tile: &Tile<'h>, rolls: bool) -> Self {
        let info = &self.fh.tile_info;
        let (row, col) = (tile.row as usize, tile.col as usize);
        let at = |starts: &[u32], i: usize| starts[i] as usize..starts[i + 1] as usize;
        let mut t = Self::with_area(
            self.seq,
            self.fh,
            self.cdfs.clone(),
            at(&info.mi_row_starts, row),
            at(&info.mi_col_starts, col),
            false,
            rolls,
            &mut Spare::default(),
        );
        // Whole-frame unit tables in every tile multiplied memory by the tile count.
        t.lr_units = Default::default();
        t.refs.clone_from(&self.refs);
        t.prev_segment_ids = Arc::clone(&self.prev_segment_ids);
        t.motion_field = Arc::clone(&self.motion_field);
        t
    }

    /// Copies what a tile decoded into its own state into the frame state,
    /// but for the planes.
    fn merge(&mut self, t: &Self) {
        // Nothing reads what blocks write past the frame.
        let (rows, cols) = (t.mi_row0..t.mi_row_end, t.mi_col0..t.mi_col_end);
        let (dst, src) = (
            (self.mi_stride, self.mi_row0, self.mi_col0),
            (t.mi_stride, t.mi_row0, t.mi_col0),
        );
        macro_rules! copy {
            ($($field:ident $([$i:literal])?),*) => {$(
                copy_rect(&mut self.$field$([$i])?, dst, &t.$field$([$i])?, src, &rows, &cols);
            )*};
        }
        // The other arrays only serve the blocks of the tile.
        copy!(skips, segment_ids);
        if !self.fh.is_intra() || self.fh.allow_intrabc {
            copy!(units);
        }
        if !filter::same_levels(self.fh) {
            copy!(lf_levels);
        }
        let scaled = |r: &std::ops::Range<usize>, n: usize| r.start / n..r.end.div_ceil(n);
        for plane in 0..self.num_planes.min(2) {
            let (sx, sy) = self.sub(plane);
            copy_rect(
                &mut self.lf_sizes[plane],
                (self.mi_stride, self.mi_row0 >> sy, self.mi_col0 >> sx),
                &t.lf_sizes[plane],
                (t.mi_stride, t.mi_row0 >> sy, t.mi_col0 >> sx),
                &scaled(&rows, 1 << sy),
                &scaled(&cols, 1 << sx),
            );
        }
        // Each unit is read by the tile holding its top left superblock.
        for &(plane, index, unit) in &t.lr_written {
            if !self.lr_units[plane].is_empty() {
                self.lr_units[plane][index] = unit;
            }
        }
        copy_rect(
            &mut self.cdef_idx,
            (self.mi_stride / 16, self.mi_row0 / 16, self.mi_col0 / 16),
            &t.cdef_idx,
            (t.mi_stride / 16, t.mi_row0 / 16, t.mi_col0 / 16),
            &scaled(&rows, 16),
            &scaled(&cols, 16),
        );
    }

    fn allocate_planes(&mut self) {
        if self.planes.is_empty() {
            let rows = self.mi_rows.next_multiple_of(32);
            self.planes = alloc_area_planes(
                self.num_planes,
                self.sub_x,
                self.sub_y,
                // No tile writes past the frame here, and picture() often finds its rows in place.
                self.mi_cols,
                rows,
                &(self.mi_row0..self.mi_row_end),
                &(self.mi_col0..self.mi_col_end),
                None,
            );
        }
    }

    /// Index in `cdef_idx` of a 64×64 block.
    fn cdef_at(&self, row16: usize, col16: usize) -> usize {
        let row = (row16 - self.mi_row0 / 16) & (self.mi_mask / 16);
        row * (self.mi_stride / 16) + col16 - self.mi_col0 / 16
    }

    /// Makes the arrays ready for the row of superblocks that starts at `r`: the blocks only write
    /// what is not 0 there.
    fn start_row(&mut self, r: usize, sb4: usize) {
        if self.mi_mask != usize::MAX {
            let start = self.mi(r, self.mi_col0);
            self.skips[start..start + sb4 * self.mi_stride].fill(false);
        }
    }

    /// The motion field motion vector storage process (§7.19) of the units before `end`: those that
    /// `out` does not have.
    fn save_mvs(&self, out: &RefFrame, end: usize) {
        for (at, saved) in out.saved_mvs.iter().enumerate().take(end.div_ceil(16)) {
            if saved.get().is_none() {
                if let Some(mvs) = self.mvs_to_save(at) {
                    let _ = saved.set(mvs);
                }
            }
        }
    }

    /// What `RefFrame::saved_mvs` keeps of the 64 rows of samples `at`, row after row, for the columns
    /// of the state: none if the frame may not be projected.
    fn mvs_to_save(&self, at: usize) -> Option<Vec<SavedMvs>> {
        let fh = self.fh;
        let still = self.seq.reduced_still_picture_header;
        if still || fh.refresh_frame_flags == 0 || fh.is_intra() {
            return None;
        }
        let backward: [bool; 8] = std::array::from_fn(|r| {
            r > 0 && relative_dist(self.seq, fh.order_hints[r], fh.order_hint) < 0
        });
        let (start, cols) = (16 * at, self.mi_col_end - self.mi_col0);
        let end = (start + 16).min(self.mi_rows);
        let mut mvs: Vec<SavedMvs> = Vec::new();
        for (row, y) in (start + 1..end).step_by(2).enumerate() {
            let units = &self.units[(y - self.mi_row0) * self.mi_stride..][..cols];
            let mut x = 1;
            while x < cols {
                let unit = &units[x];
                // The first column of units after the block.
                let w4 = usize::from(NUM_4X4_BLOCKS_WIDE[usize::from(unit.size)]);
                let next = ((x & !(w4 - 1)) + w4).max(x + 1).min(cols);
                // The second list first: it wins. REFMVS_LIMIT is `(1 << 12) - 1`.
                let kept = [1, 0].into_iter().find(|&list| {
                    let (r, mv) = (unit.refs[list], unit.mvs[list]);
                    r > INTRA_FRAME
                        && backward[r as usize]
                        && mv.iter().all(|v| v.unsigned_abs() < 1 << 12)
                });
                if let Some(list) = kept {
                    let saved = SavedMvs {
                        row: row as u8,
                        start: ((self.mi_col0 + x) >> 1) as u16,
                        end: ((self.mi_col0 + next) >> 1) as u16,
                        mv: unit.mvs[list],
                        ref_frame: unit.refs[list] as u8,
                    };
                    match mvs.last_mut() {
                        // Neighbours that move together are projected together.
                        Some(last)
                            if (last.row, last.end, last.mv, last.ref_frame)
                                == (saved.row, saved.start, saved.mv, saved.ref_frame) =>
                        {
                            last.end = saved.end;
                        }
                        _ => mvs.push(saved),
                    }
                }
                x = next | 1;
            }
        }
        Some(mvs)
    }

    /// What else the reference frame update process (§7.20) keeps of the symbols. `cdfs` are those
    /// of `frame_end_update_cdf()`.
    fn save_symbols(&self, out: &RefFrame, cdfs: Option<Box<Cdfs>>) {
        self.save_mvs(out, self.mi_rows);
        let segment_ids = match &self.fh.segmentation {
            seg if !seg.enabled => Arc::default(),
            seg if !seg.update_map => Arc::clone(&self.prev_segment_ids),
            _ => Arc::new(self.segment_ids.clone()),
        };
        out.cdfs
            .get_or_init(|| cdfs.unwrap_or_else(|| Box::new(Cdfs::clone(&self.cdfs))));
        let _ = out.segment_ids.set(segment_ids);
    }

    /// The motion field estimation process (§7.9), but for the projections themselves.
    fn motion_field_estimation(&self) -> MotionField {
        let hints = self.fh.order_hints;
        let dist = |a: u32| relative_dist(self.seq, a, self.fh.order_hint);
        let mut projections = Vec::new();
        let mut project = |src: usize, dst_sign: i32| {
            let same_size = |r: &&Arc<RefFrame>| {
                r.mi_rows == self.mi_rows && r.mi_cols == self.mi_cols && !r.intra
            };
            let Some(from) = self.refs[src].as_ref().filter(same_size) else {
                return false;
            };
            let ref_to_cur = dist(hints[src]);
            if ref_to_cur.abs() <= 31 {
                projections.push(Projection {
                    from: Arc::clone(from),
                    ref_to_cur,
                    dst_sign,
                    ref_offsets: std::array::from_fn(|r| {
                        let offset = relative_dist(self.seq, hints[src], from.order_hints[r]);
                        if r > 0 && (1..32).contains(&offset) {
                            offset as u8
                        } else {
                            0
                        }
                    }),
                });
            }
            true
        };
        let last_alt = self.refs[1].as_ref().map_or(0, |r| r.order_hints[7]);
        if last_alt != hints[4] {
            project(1, -1);
        }
        let mut stamp = 1; // MFMV_STACK_SIZE - 2
        for src in [5, 6, 7] {
            if dist(hints[src]) > 0 && (src < 7 || stamp >= 0) && project(src, 1) {
                stamp -= 1;
            }
        }
        if stamp >= 0 {
            project(2, -1);
        }
        MotionField {
            projections,
            rows: (0..self.mi_rows.div_ceil(16))
                .map(|_| OnceLock::new())
                .collect(),
        }
    }

    /// Makes the motion field of the superblocks that start at row `r`, `sb4` units high.
    fn project_rows(&self, r: usize, sb4: usize) {
        for at in r / 16..((r + sb4) / 16).min(self.motion_field.rows.len()) {
            self.motion_field.make(at, self.fh);
        }
    }

    fn picture(&mut self) -> NativePicture {
        let (w, h) = (
            self.fh.upscaled_width as usize,
            self.fh.frame_height as usize,
        );
        let planes = std::mem::take(&mut self.planes)
            .into_iter()
            .enumerate()
            .map(|(p, mut plane)| {
                let (sx, sy) = if p == 0 {
                    (0, 0)
                } else {
                    (self.sub_x, self.sub_y)
                };
                let (pw, ph) = ((w + sx) >> sx, (h + sy) >> sy);
                if plane.stride == pw && plane.data.len() >= pw * ph {
                    plane.data.truncate(pw * ph);
                    plane.data
                } else if plane.stride > pw && plane.data.len() >= (ph - 1) * plane.stride + pw {
                    for y in 1..ph {
                        let src = y * plane.stride;
                        plane.data.copy_within(src..src + pw, y * pw);
                    }
                    plane.data.truncate(pw * ph);
                    plane.data
                } else {
                    let mut samples = Vec::with_capacity(pw * ph);
                    for row in plane.data.chunks(plane.stride).take(ph) {
                        samples.extend_from_slice(&row[..pw]);
                    }
                    samples
                }
            })
            .collect();
        NativePicture {
            width: w as u32,
            height: h as u32,
            bit_depth: self.seq.color.bit_depth,
            subsampling_x: self.seq.color.subsampling_x,
            subsampling_y: self.seq.color.subsampling_y,
            planes: S::into_sample_planes(planes),
        }
    }
}

/// The block being decoded (the spec's `MiRow`, `MiSize`, `YMode`…).
#[derive(Default)]
struct Block {
    row: usize,
    col: usize,
    size: usize,
    bw4: usize,
    bh4: usize,
    has_chroma: bool,
    avail_u: bool,
    avail_l: bool,
    avail_u_chroma: bool,
    avail_l_chroma: bool,
    skip: bool,
    segment_id: usize,
    lossless: bool,
    y_mode: u8,
    uv_mode: u8,
    angle_delta_y: i32,
    angle_delta_uv: i32,
    cfl_alpha_u: i32,
    cfl_alpha_v: i32,
    filter_intra_mode: Option<u8>,
    palette_size_y: usize,
    palette_size_uv: usize,
    palette_y: [u16; 8],
    palette_u: [u16; 8],
    palette_v: [u16; 8],
    tx_size: usize,
    is_inter: bool,
    /// `RefFrame`.
    ref_frame: [i8; 2],
    /// `Mv`.
    mv: [[i32; 2]; 2],
    /// `LeftRefFrame` and `AboveRefFrame`.
    left_ref: [i8; 2],
    above_ref: [i8; 2],
    skip_mode: bool,
    ref_mv_idx: usize,
    interp_filter: [u8; 2],
    motion_mode: u8,
    interintra: bool,
    interintra_mode: u8,
    wedge_interintra: bool,
    wedge_index: usize,
    wedge_sign: usize,
    mask_type: bool,
    compound_type: u8,
    comp_group_idx: u8,
    compound_idx: u8,
    /// `NumSamples`, `NumSamplesScanned` and `CandList` of the find warp samples process.
    num_samples: usize,
    num_samples_scanned: usize,
    /// `LocalWarpParams` when `LocalValid`.
    local_warp: Option<([i32; 6], [i32; 4])>,
    max_luma_w: usize,
    max_luma_h: usize,
}

/// Luma samples of an inter frame for which one more thread is worth starting.
const INTER_AREA: usize = 1 << 17;

/// A number of colors, then the colors.
type Palette = (u8, [u16; 8]);

struct TileDecoder<'h, S: Sample = u16> {
    f: Box<FrameState<'h, S>>,
    sd: SymbolDecoder<'h>,
    cdf: Box<Cdfs>,
    row_start: usize,
    row_end: usize,
    col_start: usize,
    col_end: usize,
    current_q_index: i32,
    delta_lf: [i32; 4],
    /// See `global_warps()`.
    global_warps: [Option<([i32; 6], [i32; 4])>; 8],
    read_deltas: bool,
    ref_lr_wiener: [[[i32; 3]; 2]; 3],
    ref_sgr_xqd: [[i32; 2]; 3],
    /// `AboveLevelContext` and `LeftLevelContext`, with `AboveDcContext` and `LeftDcContext` in the
    /// 2 top bits, per plane and 4×4 unit of that plane.
    above_coefs: [Vec<u8>; 3],
    left_coefs: [Vec<u8>; 3],
    /// `BlockDecoded`, offset by one so that index 0 is the spec's -1: bit `x + 1` of row `y + 1`.
    block_decoded: [[u64; 34]; 3],
    b: Block,
    stack: MvStack,
    cand_list: [[i32; 4]; 8],
    /// Coefficient levels, `LEVEL_STRIDE` per row, all 0 between transform blocks.
    levels: Box<[u8; LEVELS]>,
    paint: Painter<S>,
    /// Where the changes to the samples go, if another thread makes them.
    queue: Option<Queue>,
    /// Positions and levels of the nonzero coefficients of a transform block: see [`POSITION`].
    nonzero: Box<[u16; 1024]>,
    /// `ColorMapY` and `ColorMapUV`, 64 entries per row.
    color_maps: [Vec<u8>; 2],
    /// `AboveSegPredContext` and `LeftSegPredContext`.
    above_seg_pred: Vec<u8>,
    left_seg_pred: Vec<u8>,
    /// `PaletteSizes` and `PaletteColors` for Y and U, of the blocks above and on the left: empty
    /// where no block can have a palette. From the first column of the tile, and by row of the
    /// superblock, 128 samples high at most: tiles may be many, and much smaller than the frame.
    above_palettes: [Vec<Palette>; 2],
    left_palettes: [Vec<Palette>; 2],
    /// Reusable buffers of intra block copy.
    inter_tmp: Vec<i32>,
    inter_pred: Vec<i32>,
}

/// `Wiener_Taps_Mid`, `Sgrproj_Xqd_Mid`.
const WIENER_TAPS_MID: [i32; 3] = [3, -7, 15];
const SGRPROJ_XQD_MID: [i32; 2] = [-32, 31];

fn round2(x: i32, n: u32) -> i32 {
    if n == 0 { x } else { (x + (1 << (n - 1))) >> n }
}

/// The get MV projection process (§7.9.3).
fn mv_projection(mv: [i16; 2], numerator: i32, denominator: u8) -> [i32; 2] {
    let factor = numerator.clamp(-31, 31) * i32::from(DIV_MULT[usize::from(denominator & 31)]);
    mv.map(|v| round2_signed(i32::from(v) * factor, 14).clamp(-(1 << 14) + 1, (1 << 14) - 1))
}

fn round2_signed(x: i32, n: u32) -> i32 {
    if x >= 0 { round2(x, n) } else { -round2(-x, n) }
}

fn tx_class(tx_type: u8) -> usize {
    match tx_type {
        10 | 12 | 14 => TX_CLASS_VERT,
        11 | 13 | 15 => TX_CLASS_HORIZ,
        _ => TX_CLASS_2D,
    }
}

fn is_smooth(mode: u8) -> bool {
    matches!(mode, SMOOTH_PRED | SMOOTH_V_PRED | SMOOTH_H_PRED)
}

fn partition_cdf(cdf: &mut Cdfs, bsl: u8, ctx: usize) -> &mut [u16] {
    match bsl {
        1 => &mut cdf.partition_w8[ctx],
        2 => &mut cdf.partition_w16[ctx],
        3 => &mut cdf.partition_w32[ctx],
        4 => &mut cdf.partition_w64[ctx],
        _ => &mut cdf.partition_w128[ctx],
    }
}

fn scan(tx: usize, tx_type: u8) -> &'static [u16] {
    if tx == TX_16X64 {
        return &DEFAULT_SCAN_16X32;
    }
    if tx == TX_64X16 {
        return &DEFAULT_SCAN_32X16;
    }
    if TX_SIZE_SQR_UP[tx] == 4 {
        return &DEFAULT_SCAN_32X32;
    }
    let class = if tx_type == IDTX {
        TX_CLASS_2D
    } else {
        tx_class(tx_type)
    };
    match (class, tx) {
        (TX_CLASS_VERT, 0) => &MROW_SCAN_4X4,
        (TX_CLASS_VERT, 5) => &MROW_SCAN_4X8,
        (TX_CLASS_VERT, 6) => &MROW_SCAN_8X4,
        (TX_CLASS_VERT, 1) => &MROW_SCAN_8X8,
        (TX_CLASS_VERT, 7) => &MROW_SCAN_8X16,
        (TX_CLASS_VERT, 8) => &MROW_SCAN_16X8,
        (TX_CLASS_VERT, 2) => &MROW_SCAN_16X16,
        (TX_CLASS_VERT, 13) => &MROW_SCAN_4X16,
        (TX_CLASS_VERT, _) => &MROW_SCAN_16X4,
        (TX_CLASS_HORIZ, 0) => &MCOL_SCAN_4X4,
        (TX_CLASS_HORIZ, 5) => &MCOL_SCAN_4X8,
        (TX_CLASS_HORIZ, 6) => &MCOL_SCAN_8X4,
        (TX_CLASS_HORIZ, 1) => &MCOL_SCAN_8X8,
        (TX_CLASS_HORIZ, 7) => &MCOL_SCAN_8X16,
        (TX_CLASS_HORIZ, 8) => &MCOL_SCAN_16X8,
        (TX_CLASS_HORIZ, 2) => &MCOL_SCAN_16X16,
        (TX_CLASS_HORIZ, 13) => &MCOL_SCAN_4X16,
        (TX_CLASS_HORIZ, _) => &MCOL_SCAN_16X4,
        (_, 0) => &DEFAULT_SCAN_4X4,
        (_, 5) => &DEFAULT_SCAN_4X8,
        (_, 6) => &DEFAULT_SCAN_8X4,
        (_, 1) => &DEFAULT_SCAN_8X8,
        (_, 7) => &DEFAULT_SCAN_8X16,
        (_, 8) => &DEFAULT_SCAN_16X8,
        (_, 2) => &DEFAULT_SCAN_16X16,
        (_, 9) => &DEFAULT_SCAN_16X32,
        (_, 10) => &DEFAULT_SCAN_32X16,
        (_, 13) => &DEFAULT_SCAN_4X16,
        (_, 14) => &DEFAULT_SCAN_16X4,
        (_, 15) => &DEFAULT_SCAN_8X32,
        (_, 16) => &DEFAULT_SCAN_32X8,
        _ => &DEFAULT_SCAN_32X32,
    }
}

/// What [`LevelReader`] needs of a position of a 2D scan: its place in the levels in 11 bits, the
/// position in 10 bits, then what it adds to the context of `coeff_base` in 5 bits, and to that of
/// `coeff_br`.
type Place = u32;

const fn places<const N: usize>(scan: &[u16; N], tx: usize) -> [Place; N] {
    const fn min(v: usize, max: usize) -> usize {
        if v < max { v } else { max }
    }
    // Only the first 32 columns of a transform have coefficients.
    let log2w = min(TX_WIDTH_LOG2[tx] as usize, 5);
    let mut out = [0; N];
    let mut i = 0;
    while i < N {
        let pos = scan[i] as usize;
        let (row, col) = (pos >> log2w, pos & ((1 << log2w) - 1));
        let base = COEFF_BASE_CTX_OFFSET[tx][min(row, 4)][min(col, 4)] as u32;
        let br = if row < 2 && col < 2 { 7 } else { 14 };
        out[i] = (row * LEVEL_STRIDE + col) as u32 | (pos as u32) << 11 | base << 21 | br << 26;
        i += 1;
    }
    out
}

/// The [`Place`]s of the scan of 2D transforms.
fn scan_places(tx: usize) -> &'static [Place] {
    macro_rules! places {
        ($($tx:literal $(| $same:literal)? $scan:ident,)*) => {
            match tx {
                $($tx $(| $same)? => {
                    static PLACES: [Place; $scan.len()] = places(&$scan, $tx);
                    &PLACES
                })*
                _ => {
                    static PLACES: [Place; 1024] = places(&DEFAULT_SCAN_32X32, 3);
                    &PLACES
                }
            }
        };
    }
    places!(
        0 DEFAULT_SCAN_4X4,
        1 DEFAULT_SCAN_8X8,
        2 DEFAULT_SCAN_16X16,
        5 DEFAULT_SCAN_4X8,
        6 DEFAULT_SCAN_8X4,
        7 DEFAULT_SCAN_8X16,
        8 DEFAULT_SCAN_16X8,
        9 | 17 DEFAULT_SCAN_16X32,
        10 | 18 DEFAULT_SCAN_32X16,
        11 DEFAULT_SCAN_32X32,
        12 DEFAULT_SCAN_32X32,
        13 DEFAULT_SCAN_4X16,
        14 DEFAULT_SCAN_16X4,
        15 DEFAULT_SCAN_8X32,
        16 DEFAULT_SCAN_32X8,
    )
}

/// `neg_deinterleave()`.
fn neg_deinterleave(diff: i32, r: i32, max: i32) -> i32 {
    if r == 0 {
        return diff;
    }
    if r >= max - 1 {
        return max - diff - 1;
    }
    let near = if 2 * r < max {
        2 * r
    } else {
        2 * (max - r - 1)
    };
    if diff <= near {
        if diff & 1 == 1 {
            r + ((diff + 1) >> 1)
        } else {
            r - (diff >> 1)
        }
    } else if 2 * r < max {
        diff
    } else {
        max - (diff + 1)
    }
}

/// The context of `dc_sign` (§8.3.2), from the contexts around a transform block: bit 7 is set
/// where the DC was positive, bit 6 where it was negative.
fn dc_sign_ctx(around: [u128; 2]) -> usize {
    let count = |bit: u32| {
        let ones = |contexts: u128| (contexts >> bit) & u128::from_ne_bytes([1; 16]);
        // At most 2 in each byte, then 32 in the highest one.
        let sum = ones(around[0]) + ones(around[1]);
        let sum = (sum as u64) + (sum >> 64) as u64;
        sum.wrapping_mul(u64::from_ne_bytes([1; 8])) >> 56
    };
    let (positive, negative) = (count(7), count(6));
    if positive == negative {
        0
    } else {
        1 + usize::from(positive > negative)
    }
}

/// `inverse_recenter()`.
fn inverse_recenter(r: i32, v: i32) -> i32 {
    if v > 2 * r {
        v
    } else if v & 1 == 1 {
        r - ((v + 1) >> 1)
    } else {
        r + (v >> 1)
    }
}

/// Masks of the first bytes of 16, by their number.
static FIRST_BYTES: [u128; 17] = {
    let mut masks = [0; 17];
    let mut n = 1;
    while n < 17 {
        masks[n] = u128::MAX >> (128 - 8 * n);
        n += 1;
    }
    masks
};

impl<'h, S: Sample> TileDecoder<'h, S> {
    /// The decoder of `tile`, which paints with `paint`: one whose buffers are back to zero.
    fn new(f: Box<FrameState<'h, S>>, tile: &Tile<'h>, paint: Painter<S>) -> Result<Self, Error> {
        let info = &f.fh.tile_info;
        let (row, col) = (tile.row as usize, tile.col as usize);
        let q = f.fh.quantization.base_q_idx;
        let above = f.mi_cols.next_multiple_of(32) + 32;
        let left = f.mi_rows.next_multiple_of(32) + 32;
        let width = (info.mi_col_starts[col + 1] - info.mi_col_starts[col]) as usize;
        let palettes = |len| {
            let len = len * usize::from(f.fh.allow_screen_content_tools);
            std::array::from_fn(|_| vec![(0, [0; 8]); len])
        };
        Ok(Self {
            sd: SymbolDecoder::new(tile.data, f.fh.disable_cdf_update)?,
            cdf: Box::new(Cdfs::clone(&f.cdfs)),
            row_start: info.mi_row_starts[row] as usize,
            row_end: info.mi_row_starts[row + 1] as usize,
            col_start: info.mi_col_starts[col] as usize,
            col_end: info.mi_col_starts[col + 1] as usize,
            current_q_index: i32::from(q),
            delta_lf: [0; 4],
            global_warps: f.global_warps(),
            read_deltas: false,
            ref_lr_wiener: [[WIENER_TAPS_MID; 2]; 3],
            ref_sgr_xqd: [SGRPROJ_XQD_MID; 3],
            above_coefs: std::array::from_fn(|_| vec![0; above]),
            left_coefs: std::array::from_fn(|_| vec![0; left]),
            block_decoded: [[0; 34]; 3],
            b: Block::default(),
            stack: MvStack::default(),
            cand_list: Default::default(),
            levels: Box::new([0; LEVELS]),
            paint,
            queue: None,
            nonzero: Box::new([0; 1024]),
            color_maps: [vec![0; 64 * 64], vec![0; 64 * 64]],
            above_seg_pred: vec![0; above],
            left_seg_pred: vec![0; left],
            above_palettes: palettes(width.next_multiple_of(32) + 32),
            left_palettes: palettes(32),
            inter_tmp: Vec::new(),
            inter_pred: Vec::new(),
            f,
        })
    }

    #[inline(always)]
    fn sym(&mut self, cdf: impl FnOnce(&mut Cdfs) -> &mut [u16]) -> Result<usize, Error> {
        self.sd.read_symbol(cdf(&mut self.cdf))
    }

    #[inline(always)]
    fn lit(&mut self, n: u32) -> Result<u32, Error> {
        self.sd.read_literal(n)
    }

    fn is_inside(&self, row: isize, col: isize) -> bool {
        col >= self.col_start as isize
            && col < self.col_end as isize
            && row >= self.row_start as isize
            && row < self.row_end as isize
    }

    fn sb_size(&self) -> usize {
        if self.f.seq.use_128x128_superblock {
            BLOCK_128X128
        } else {
            BLOCK_64X64
        }
    }

    /// `decode_tile()`; returns the state, the tile's final CDFs and the painter, for the next tile.
    #[allow(clippy::type_complexity)] // What the decoder was made of.
    fn decode(mut self) -> Result<(Box<FrameState<'h, S>>, Box<Cdfs>, Painter<S>), Error> {
        let sb4 = usize::from(NUM_4X4_BLOCKS_WIDE[self.sb_size()]);
        for r in (self.row_start..self.row_end).step_by(sb4) {
            self.decode_row(r, sb4)?;
        }
        self.sd.finish()?;
        Ok((self.f, self.cdf, self.paint))
    }

    /// Decodes the row of superblocks that starts at `r`.
    fn decode_row(&mut self, r: usize, sb4: usize) -> Result<(), Error> {
        self.decode_row_with(r, sb4, |_| ())
    }

    /// [`decode_row`](Self::decode_row), which calls `read` after each superblock.
    fn decode_row_with(
        &mut self,
        r: usize,
        sb4: usize,
        mut read: impl FnMut(&mut Self),
    ) -> Result<(), Error> {
        self.f.project_rows(r, sb4);
        self.f.start_row(r, sb4);
        let sb_size = self.sb_size();
        for left in &mut self.left_coefs {
            left.fill(0);
        }
        self.left_seg_pred.fill(0);
        for c in (self.col_start..self.col_end).step_by(sb4) {
            self.read_deltas = self.f.fh.delta_q_present;
            self.clear_cdef(r, c);
            self.clear_block_decoded_flags(r, c, sb4);
            self.read_lr(r, c, sb_size)?;
            self.decode_partition(r, c, sb_size)?;
            read(self);
        }
        Ok(())
    }

    fn clear_cdef(&mut self, r: usize, c: usize) {
        let n = if self.f.seq.use_128x128_superblock {
            2
        } else {
            1
        };
        for i in 0..n {
            for j in 0..n {
                let at = self.f.cdef_at((r >> 4) + i, (c >> 4) + j);
                self.f.cdef_idx[at] = -1;
            }
        }
    }

    fn clear_block_decoded_flags(&mut self, r: usize, c: usize, sb4: usize) {
        for plane in 0..self.f.num_planes {
            let (sx, sy) = if plane > 0 {
                (self.f.sub_x, self.f.sub_y)
            } else {
                (0, 0)
            };
            clear_block_decoded(
                &mut self.block_decoded[plane],
                (sb4 >> sx, sb4 >> sy),
                ((self.col_end - c) >> sx, (self.row_end - r) >> sy),
            );
        }
    }

    /// `read_lr()`: loop restoration coefficients.
    fn read_lr(&mut self, r: usize, c: usize, bsize: usize) -> Result<(), Error> {
        let fh = self.f.fh;
        if fh.allow_intrabc {
            return Ok(());
        }
        let w = usize::from(NUM_4X4_BLOCKS_WIDE[bsize]);
        let h = usize::from(NUM_4X4_BLOCKS_HIGH[bsize]);
        for plane in 0..self.f.num_planes {
            let frame_type = fh.restoration.types[plane];
            if frame_type == RestorationType::None {
                continue;
            }
            let (sx, sy) = self.f.sub(plane);
            let unit = usize::from(fh.restoration.unit_size[plane]);
            let (unit_rows, unit_cols) = self.f.lr_unit_counts(plane);
            let row_start = (r * (4 >> sy)).div_ceil(unit);
            let row_end = unit_rows.min(((r + h) * (4 >> sy)).div_ceil(unit));
            let (num, den) = if fh.upscaled_width != fh.frame_width {
                ((4 >> sx) * usize::from(fh.superres_denom), unit * 8)
            } else {
                (4 >> sx, unit)
            };
            let col_start = (c * num).div_ceil(den);
            let col_end = unit_cols.min(((c + w) * num).div_ceil(den));
            for unit_row in row_start..row_end {
                for unit_col in col_start..col_end {
                    let u = self.read_lr_unit(plane, frame_type)?;
                    let index = unit_row * unit_cols + unit_col;
                    match self.f.lr_units[plane].get_mut(index) {
                        Some(dst) => *dst = u,
                        None => self.f.lr_written.push((plane, index, u)),
                    }
                }
            }
        }
        Ok(())
    }

    fn read_lr_unit(&mut self, plane: usize, frame_type: RestorationType) -> Result<LrUnit, Error> {
        let kind = match frame_type {
            RestorationType::Wiener => {
                if self.sym(|c| &mut c.use_wiener)? == 1 {
                    1
                } else {
                    0
                }
            }
            RestorationType::Sgrproj => {
                if self.sym(|c| &mut c.use_sgrproj)? == 1 {
                    2
                } else {
                    0
                }
            }
            _ => self.sym(|c| &mut c.restoration_type)?,
        };
        let mut unit = LrUnit {
            kind: kind as u8,
            ..LrUnit::default()
        };
        if kind == 1 {
            const MIN: [i32; 3] = [-5, -23, -17];
            const MAX: [i32; 3] = [10, 8, 46];
            const K: [u32; 3] = [1, 2, 3];
            for pass in 0..2 {
                for j in usize::from(plane > 0)..3 {
                    let r = self.ref_lr_wiener[plane][pass][j];
                    let v = self.signed_subexp(MIN[j], MAX[j] + 1, K[j], r)?;
                    self.ref_lr_wiener[plane][pass][j] = v;
                    unit.wiener[pass][j] = v;
                }
            }
        } else if kind == 2 {
            const MIN: [i32; 2] = [-96, -32];
            const MAX: [i32; 2] = [31, 95];
            let set = self.lit(4)? as usize;
            unit.sgr_set = set as u8;
            for i in 0..2 {
                let v = if SGR_PARAMS[set][i * 2] != 0 {
                    self.signed_subexp(MIN[i], MAX[i] + 1, 4, self.ref_sgr_xqd[plane][i])?
                } else if i == 1 {
                    ((1 << 7) - self.ref_sgr_xqd[plane][0]).clamp(MIN[i], MAX[i])
                } else {
                    0
                };
                self.ref_sgr_xqd[plane][i] = v;
                unit.sgr_xqd[i] = v;
            }
        }
        Ok(unit)
    }

    /// `decode_signed_subexp_with_ref_bool()`.
    fn signed_subexp(&mut self, low: i32, high: i32, k: u32, r: i32) -> Result<i32, Error> {
        let mx = high - low;
        let r = r - low;
        // decode_subexp_bool()
        let (mut i, mut mk) = (0u32, 0i32);
        let v = loop {
            let b2 = if i > 0 { k + i - 1 } else { k };
            let a = 1 << b2;
            if mx <= mk + 3 * a {
                break self.read_ns((mx - mk) as u32)? as i32 + mk;
            } else if self.lit(1)? == 1 {
                i += 1;
                mk += a;
            } else {
                break self.lit(b2)? as i32 + mk;
            }
        };
        let x = if (r << 1) <= mx {
            inverse_recenter(r, v)
        } else {
            mx - 1 - inverse_recenter(mx - 1 - r, v)
        };
        Ok(x + low)
    }

    /// `NS(n)`: a value below `n`, its bits read as literals.
    fn read_ns(&mut self, n: u32) -> Result<u32, Error> {
        let w = n.ilog2() + 1;
        let m = (1 << w) - n;
        let v = self.lit(w - 1)?;
        if v < m {
            return Ok(v);
        }
        Ok((v << 1) - m + self.lit(1)?)
    }

    fn decode_partition(&mut self, r: usize, c: usize, bsize: usize) -> Result<(), Error> {
        if r >= self.f.mi_rows || c >= self.f.mi_cols {
            return Ok(());
        }
        let avail_u = self.is_inside(r as isize - 1, c as isize);
        let avail_l = self.is_inside(r as isize, c as isize - 1);
        let num4x4 = usize::from(NUM_4X4_BLOCKS_WIDE[bsize]);
        let half = num4x4 >> 1;
        let quarter = half >> 1;
        let has_rows = r + half < self.f.mi_rows;
        let has_cols = c + half < self.f.mi_cols;
        let partition = if bsize < BLOCK_8X8 {
            PARTITION_NONE
        } else {
            let bsl = MI_WIDTH_LOG2[bsize];
            let above = avail_u && MI_WIDTH_LOG2[self.f.mi_size(self.f.near(r - 1, c))] < bsl;
            let left = avail_l && MI_HEIGHT_LOG2[self.f.mi_size(self.f.near(r, c - 1))] < bsl;
            let ctx = usize::from(left) * 2 + usize::from(above);
            if has_rows && has_cols {
                self.sym(|cdf| partition_cdf(cdf, bsl, ctx))?
            } else if has_cols || has_rows {
                let p = partition_cdf(&mut self.cdf, bsl, ctx);
                let prob = |i: usize| i32::from(p[i]) - i32::from(p[i - 1]);
                let mut psum = if has_cols {
                    // split_or_horz
                    prob(PARTITION_VERT)
                        + prob(PARTITION_SPLIT)
                        + prob(PARTITION_HORZ_A)
                        + prob(PARTITION_VERT_A)
                        + prob(PARTITION_VERT_B)
                } else {
                    // split_or_vert
                    prob(PARTITION_HORZ)
                        + prob(PARTITION_SPLIT)
                        + prob(PARTITION_HORZ_A)
                        + prob(PARTITION_HORZ_B)
                        + prob(PARTITION_VERT_A)
                };
                if bsize != BLOCK_128X128 {
                    psum += prob(if has_cols {
                        PARTITION_VERT_4
                    } else {
                        PARTITION_HORZ_4
                    });
                }
                let mut cdf = [((1 << 15) - psum) as u16, 1 << 15, 0];
                let split = self.sd.read_symbol(&mut cdf)? == 1;
                match (split, has_cols) {
                    (true, _) => PARTITION_SPLIT,
                    (false, true) => PARTITION_HORZ,
                    (false, false) => PARTITION_VERT,
                }
            } else {
                PARTITION_SPLIT
            }
        };
        let sub = usize::from(PARTITION_SUBSIZE[partition][bsize]);
        let split = usize::from(PARTITION_SUBSIZE[PARTITION_SPLIT][bsize]);
        match partition {
            PARTITION_NONE => self.decode_block(r, c, sub)?,
            PARTITION_HORZ => {
                self.decode_block(r, c, sub)?;
                if has_rows {
                    self.decode_block(r + half, c, sub)?;
                }
            }
            PARTITION_VERT => {
                self.decode_block(r, c, sub)?;
                if has_cols {
                    self.decode_block(r, c + half, sub)?;
                }
            }
            PARTITION_SPLIT => {
                self.decode_partition(r, c, sub)?;
                self.decode_partition(r, c + half, sub)?;
                self.decode_partition(r + half, c, sub)?;
                self.decode_partition(r + half, c + half, sub)?;
            }
            PARTITION_HORZ_A => {
                self.decode_block(r, c, split)?;
                self.decode_block(r, c + half, split)?;
                self.decode_block(r + half, c, sub)?;
            }
            PARTITION_HORZ_B => {
                self.decode_block(r, c, sub)?;
                self.decode_block(r + half, c, split)?;
                self.decode_block(r + half, c + half, split)?;
            }
            PARTITION_VERT_A => {
                self.decode_block(r, c, split)?;
                self.decode_block(r + half, c, split)?;
                self.decode_block(r, c + half, sub)?;
            }
            PARTITION_VERT_B => {
                self.decode_block(r, c, sub)?;
                self.decode_block(r, c + half, split)?;
                self.decode_block(r + half, c + half, split)?;
            }
            PARTITION_HORZ_4 => {
                for i in 0..4 {
                    if i < 3 || r + quarter * 3 < self.f.mi_rows {
                        self.decode_block(r + quarter * i, c, sub)?;
                    }
                }
            }
            _ => {
                for i in 0..4 {
                    if i < 3 || c + quarter * 3 < self.f.mi_cols {
                        self.decode_block(r, c + quarter * i, sub)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn decode_block(&mut self, r: usize, c: usize, size: usize) -> Result<(), Error> {
        let (sx, sy) = (self.f.sub_x, self.f.sub_y);
        let bw4 = usize::from(NUM_4X4_BLOCKS_WIDE[size]);
        let bh4 = usize::from(NUM_4X4_BLOCKS_HIGH[size]);
        if self.f.num_planes > 1 && SUBSAMPLED_SIZE[size][sx][sy] == BLOCK_INVALID {
            return Err(Error::Invalid(
                "block size not allowed by the chroma subsampling",
            ));
        }
        let has_chroma = !((bh4 == 1 && sy == 1 && r & 1 == 0)
            || (bw4 == 1 && sx == 1 && c & 1 == 0))
            && self.f.num_planes > 1;
        let avail_u = self.is_inside(r as isize - 1, c as isize);
        let avail_l = self.is_inside(r as isize, c as isize - 1);
        let (mut avail_u_chroma, mut avail_l_chroma) = (avail_u, avail_l);
        if has_chroma {
            if sy == 1 && bh4 == 1 {
                avail_u_chroma = self.is_inside(r as isize - 2, c as isize);
            }
            if sx == 1 && bw4 == 1 {
                avail_l_chroma = self.is_inside(r as isize, c as isize - 2);
            }
        } else {
            (avail_u_chroma, avail_l_chroma) = (false, false);
        }
        self.b = Block {
            row: r,
            col: c,
            size,
            bw4,
            bh4,
            has_chroma,
            avail_u,
            avail_l,
            avail_u_chroma,
            avail_l_chroma,
            ..Block::default()
        };
        let intra_frame = self.f.fh.is_intra();
        if intra_frame {
            self.intra_frame_mode_info()?;
        } else {
            self.inter_frame_mode_info()?;
        }
        self.palette_tokens()?;
        self.read_block_tx_size()?;
        let b = &self.b;
        let (start, stride, wh) = (self.f.mi(r, c), self.f.mi_stride, (bw4, bh4));
        let near = self.f.near(r, c);
        let f = &mut *self.f;
        if b.ref_frame[0] == INTRA_FRAME && has_chroma {
            predict::fill_rect(&mut f.uv_modes, near, stride, wh, b.uv_mode);
        }
        if !f.units.is_empty() {
            let mut unit = Unit {
                refs: b.ref_frame,
                mode: b.y_mode,
                size: size as u8,
                ..Unit::default()
            };
            if b.is_inter {
                // Those of valid streams have 15 bits.
                unit.mvs = b.mv.map(|mv| mv.map(|v| v as i16));
                unit.filters = b.interp_filter;
                unit.comp_group_idx = b.comp_group_idx;
                unit.compound_idx = b.compound_idx;
            }
            fill_units(&mut f.units, start, stride, wh, &unit);
        } else {
            predict::fill_rect(&mut f.y_modes, near, stride, wh, b.y_mode);
        }
        if b.skip {
            self.reset_block_context();
        }
        if self.b.is_inter {
            if intra_frame {
                self.predict_intrabc();
            } else {
                self.predict_inter_block()?;
            }
        }
        if self.b.is_inter && self.b.skip && !self.b.lossless {
            self.no_residual();
        } else {
            self.residual()?;
        }
        let b = &self.b;
        let f = &mut *self.f;
        if b.is_inter && intra_frame {
            predict::fill_rect(&mut f.is_inters, start, stride, wh, true);
        }
        if b.skip_mode {
            predict::fill_rect(&mut f.skip_modes, start, stride, wh, true);
        }
        if b.skip {
            predict::fill_rect(&mut f.skips, start, stride, wh, true);
        }
        if f.units.is_empty() {
            predict::fill_rect(&mut f.mi_sizes, near, stride, wh, size as u8);
        }
        if b.segment_id > 0 {
            predict::fill_rect(&mut f.segment_ids, start, stride, wh, b.segment_id as u8);
        }
        if !filter::same_levels(f.fh) {
            let levels =
                filter::block_levels(f.fh, b.segment_id, b.ref_frame[0], b.y_mode, self.delta_lf);
            // Only the edges of prediction blocks are filtered in a skipped inter block, whose
            // transforms are as large as itself but without loss or over 64 samples, 32 in chroma.
            let largest = if sx & sy == 1 { 16 } else { 8 };
            if b.skip && b.ref_frame[0] > INTRA_FRAME && (b.lossless || bw4.max(bh4) > largest) {
                filter::fill_inside(&mut f.lf_levels[start..], stride, wh, (sx, sy), levels);
            } else {
                predict::fill_rect(&mut f.lf_levels, start, stride, wh, levels);
            }
        }
        if self.f.fh.allow_screen_content_tools {
            for (plane, n, colors) in [
                (0, b.palette_size_y, b.palette_y),
                (1, b.palette_size_uv, b.palette_u),
            ] {
                let above = &mut self.above_palettes[plane][c - self.col_start..][..bw4];
                let left = &mut self.left_palettes[plane][r & 31..][..bh4];
                if n > 0 {
                    above.fill((n as u8, colors));
                    left.fill((n as u8, colors));
                } else {
                    // Without a palette, the colors are not read.
                    above.iter_mut().chain(left).for_each(|p| p.0 = 0);
                }
            }
        }
        Ok(())
    }

    fn reset_block_context(&mut self) {
        let b = &self.b;
        for plane in 0..1 + 2 * usize::from(b.has_chroma) {
            let (sx, sy) = if plane > 0 {
                (self.f.sub_x, self.f.sub_y)
            } else {
                (0, 0)
            };
            self.above_coefs[plane][b.col >> sx..(b.col + b.bw4) >> sx].fill(0);
            self.left_coefs[plane][b.row >> sy..(b.row + b.bh4) >> sy].fill(0);
        }
    }

    fn seg_feature_active(&self, segment_id: usize, feature: usize) -> bool {
        let seg = &self.f.fh.segmentation;
        seg.enabled && seg.feature_enabled[segment_id][feature]
    }

    fn intra_frame_mode_info(&mut self) -> Result<(), Error> {
        self.b.ref_frame = [INTRA_FRAME, NONE];
        let pre_skip = self.f.fh.segmentation.seg_id_pre_skip;
        if pre_skip {
            self.intra_segment_id()?;
        }
        self.read_skip()?;
        if !pre_skip {
            self.intra_segment_id()?;
        }
        self.read_cdef()?;
        self.read_delta_qindex()?;
        self.read_delta_lf()?;
        self.read_deltas = false;
        if self.f.fh.allow_intrabc && self.sym(|c| &mut c.intrabc)? == 1 {
            // An inter block predicted from the frame itself, with YMode and UVMode DC_PRED.
            self.b.is_inter = true;
            self.b.interp_filter = [BILINEAR; 2];
            self.b.mv[0] = self.intrabc_mv()?;
            return Ok(());
        }

        let (row, col) = (self.b.row, self.b.col);
        let above = if self.b.avail_u {
            self.f.y_mode(self.f.near(row - 1, col))
        } else {
            DC_PRED
        };
        let left = if self.b.avail_l {
            self.f.y_mode(self.f.near(row, col - 1))
        } else {
            DC_PRED
        };
        let above = usize::from(INTRA_MODE_CONTEXT[usize::from(above)]);
        let left = usize::from(INTRA_MODE_CONTEXT[usize::from(left)]);
        let y_mode = self.sym(|c| &mut c.intra_frame_y_mode[above][left])? as u8;
        self.intra_modes(y_mode)
    }

    /// `read_skip()`.
    fn read_skip(&mut self) -> Result<(), Error> {
        let pre_skip = self.f.fh.segmentation.seg_id_pre_skip;
        self.b.skip = if pre_skip && self.seg_feature_active(self.b.segment_id, SEG_LVL_SKIP) {
            true
        } else {
            let mut ctx = 0;
            if self.b.avail_u {
                ctx += usize::from(self.f.skips[self.f.mi(self.b.row - 1, self.b.col)]);
            }
            if self.b.avail_l {
                ctx += usize::from(self.f.skips[self.f.mi(self.b.row, self.b.col - 1)]);
            }
            self.sym(|c| &mut c.skip[ctx])? == 1
        };
        Ok(())
    }

    /// The modes of an intra block after `y_mode`: angles, chroma mode, palette and filter.
    fn intra_modes(&mut self, y_mode: u8) -> Result<(), Error> {
        self.b.y_mode = y_mode;
        self.b.angle_delta_y = self.angle_info(self.b.y_mode)?;
        let size = self.b.size;
        let bw = 4 * usize::from(NUM_4X4_BLOCKS_WIDE[size]);
        let bh = 4 * usize::from(NUM_4X4_BLOCKS_HIGH[size]);
        if self.b.has_chroma {
            let cfl_allowed = if self.b.lossless {
                SUBSAMPLED_SIZE[size][self.f.sub_x][self.f.sub_y] == BLOCK_4X4 as u8
            } else {
                bw.max(bh) <= 32
            };
            let y_mode = usize::from(self.b.y_mode);
            self.b.uv_mode = if cfl_allowed {
                self.sym(|c| &mut c.uv_mode_cfl_allowed[y_mode])?
            } else {
                self.sym(|c| &mut c.uv_mode_cfl_not_allowed[y_mode])?
            } as u8;
            if self.b.uv_mode == UV_CFL_PRED {
                self.read_cfl_alphas()?;
            }
            self.b.angle_delta_uv = self.angle_info(self.b.uv_mode)?;
        }
        if size >= BLOCK_8X8 && bw <= 64 && bh <= 64 && self.f.fh.allow_screen_content_tools {
            self.palette_mode_info()?;
        }
        // filter_intra_mode_info()
        if self.f.seq.enable_filter_intra
            && self.b.y_mode == DC_PRED
            && self.b.palette_size_y == 0
            && bw.max(bh) <= 32
            && self.sym(|c| &mut c.filter_intra[size])? == 1
        {
            self.b.filter_intra_mode = Some(self.sym(|c| &mut c.filter_intra_mode)? as u8);
        }
        Ok(())
    }

    fn palette_mode_info(&mut self) -> Result<(), Error> {
        let size = self.b.size;
        let bsize_ctx = usize::from(MI_WIDTH_LOG2[size] + MI_HEIGHT_LOG2[size]) - 2;
        let bd = self.f.bit_depth;
        let (row, col) = (self.b.row, self.b.col);
        if self.b.y_mode == DC_PRED {
            let ctx =
                usize::from(self.b.avail_u && self.above_palettes[0][col - self.col_start].0 > 0)
                    + usize::from(self.b.avail_l && self.left_palettes[0][row & 31].0 > 0);
            if self.sym(|c| &mut c.palette_y_mode[bsize_ctx][ctx])? == 1 {
                let n = self.sym(|c| &mut c.palette_y_size[bsize_ctx])? + 2;
                self.b.palette_size_y = n;
                self.b.palette_y = self.palette_colors(0, n, 1)?;
            }
        }
        if self.b.has_chroma && self.b.uv_mode == DC_PRED {
            let ctx = usize::from(self.b.palette_size_y > 0);
            if self.sym(|c| &mut c.palette_uv_mode[ctx])? == 1 {
                let n = self.sym(|c| &mut c.palette_uv_size[bsize_ctx])? + 2;
                self.b.palette_size_uv = n;
                self.b.palette_u = self.palette_colors(1, n, 0)?;
                let max = 1i32 << bd;
                if self.lit(1)? == 1 {
                    // delta_encode_palette_colors_v
                    let bits = bd - 4 + self.lit(2)?;
                    let mut prev = self.lit(bd)? as i32;
                    self.b.palette_v[0] = prev as u16;
                    for i in 1..n {
                        let mut delta = self.lit(bits)? as i32;
                        if delta != 0 && self.lit(1)? == 1 {
                            delta = -delta;
                        }
                        let mut val = prev + delta;
                        if val < 0 {
                            val += max;
                        }
                        if val >= max {
                            val -= max;
                        }
                        prev = val.clamp(0, max - 1);
                        self.b.palette_v[i] = prev as u16;
                    }
                } else {
                    for i in 0..n {
                        self.b.palette_v[i] = self.lit(bd)? as u16;
                    }
                }
            }
        }
        Ok(())
    }

    /// The colors of the Y (`plane` 0, deltas offset by 1) or U (`plane` 1) palette.
    fn palette_colors(&mut self, plane: usize, n: usize, offset: i32) -> Result<[u16; 8], Error> {
        let bd = self.f.bit_depth;
        let (cache, cached) = self.palette_cache(plane);
        let mut colors = [0u16; 8];
        let mut idx = 0;
        for &c in &cache[..cached] {
            if idx == n {
                break;
            }
            if self.lit(1)? == 1 {
                colors[idx] = c;
                idx += 1;
            }
        }
        if idx < n {
            colors[idx] = self.lit(bd)? as u16;
            idx += 1;
        }
        if idx < n {
            let mut bits = bd - 3 + self.lit(2)?;
            let max = (1i32 << bd) - 1;
            while idx < n {
                let delta = self.lit(bits)? as i32 + offset;
                let c = (i32::from(colors[idx - 1]) + delta).clamp(0, max);
                colors[idx] = c as u16;
                let range = (1 << bd) - c - offset;
                // CeilLog2( range )
                bits = bits.min(if range < 2 {
                    0
                } else {
                    (range - 1).ilog2() + 1
                });
                idx += 1;
            }
        }
        colors[..n].sort_unstable();
        Ok(colors)
    }

    /// `get_palette_cache()`: the above and left palettes, both sorted, merged without duplicates,
    /// and how many colors that makes.
    fn palette_cache(&self, plane: usize) -> ([u16; 16], usize) {
        let (row, col) = (self.b.row, self.b.col);
        let none = (0, [0; 8]);
        let above = match (row * 4) % 64 != 0 && self.b.avail_u {
            true => &self.above_palettes[plane][col - self.col_start],
            false => &none,
        };
        let left = match self.b.avail_l {
            true => &self.left_palettes[plane][row & 31],
            false => &none,
        };
        let mut above = &above.1[..usize::from(above.0)];
        let mut left = &left.1[..usize::from(left.0)];
        let (mut colors, mut n) = ([0; 16], 0);
        while let Some(&color) = above.iter().chain(left).next() {
            let color = left.first().map_or(color, |&other| color.min(other));
            while let [first, rest @ ..] = above {
                if *first != color {
                    break;
                }
                above = rest;
            }
            while let [first, rest @ ..] = left {
                if *first != color {
                    break;
                }
                left = rest;
            }
            colors[n] = color;
            n += 1;
        }
        (colors, n)
    }

    /// `palette_tokens()`: the color index maps.
    fn palette_tokens(&mut self) -> Result<(), Error> {
        let b = &self.b;
        let mut block_w = 4 * b.bw4;
        let mut block_h = 4 * b.bh4;
        let mut onscreen_w = block_w.min((self.f.mi_cols - b.col) * 4);
        let mut onscreen_h = block_h.min((self.f.mi_rows - b.row) * 4);
        let (n_y, n_uv) = (b.palette_size_y, b.palette_size_uv);
        if n_y > 0 {
            self.color_map(0, n_y, block_w, block_h, onscreen_w, onscreen_h)?;
        }
        if n_uv > 0 {
            let (sx, sy) = (self.f.sub_x, self.f.sub_y);
            (block_w, block_h, onscreen_w, onscreen_h) = (
                block_w >> sx,
                block_h >> sy,
                onscreen_w >> sx,
                onscreen_h >> sy,
            );
            if block_w < 4 {
                block_w += 2;
                onscreen_w += 2;
            }
            if block_h < 4 {
                block_h += 2;
                onscreen_h += 2;
            }
            self.color_map(1, n_uv, block_w, block_h, onscreen_w, onscreen_h)?;
        }
        Ok(())
    }

    fn color_map(
        &mut self,
        map: usize,
        n: usize,
        block_w: usize,
        block_h: usize,
        onscreen_w: usize,
        onscreen_h: usize,
    ) -> Result<(), Error> {
        const STRIDE: usize = 64;
        self.color_maps[map][0] = self.read_ns(n as u32)? as u8;
        let (m, sd, c) = (&mut self.color_maps[map], &mut self.sd, &mut *self.cdf);
        let size = (onscreen_w, onscreen_h);
        match (map, n) {
            (0, 2) => color_indices(m, sd, &mut c.palette_size_2_y_color, size),
            (0, 3) => color_indices(m, sd, &mut c.palette_size_3_y_color, size),
            (0, 4) => color_indices(m, sd, &mut c.palette_size_4_y_color, size),
            (0, 5) => color_indices(m, sd, &mut c.palette_size_5_y_color, size),
            (0, 6) => color_indices(m, sd, &mut c.palette_size_6_y_color, size),
            (0, 7) => color_indices(m, sd, &mut c.palette_size_7_y_color, size),
            (0, _) => color_indices(m, sd, &mut c.palette_size_8_y_color, size),
            (_, 2) => color_indices(m, sd, &mut c.palette_size_2_uv_color, size),
            (_, 3) => color_indices(m, sd, &mut c.palette_size_3_uv_color, size),
            (_, 4) => color_indices(m, sd, &mut c.palette_size_4_uv_color, size),
            (_, 5) => color_indices(m, sd, &mut c.palette_size_5_uv_color, size),
            (_, 6) => color_indices(m, sd, &mut c.palette_size_6_uv_color, size),
            (_, 7) => color_indices(m, sd, &mut c.palette_size_7_uv_color, size),
            (_, _) => color_indices(m, sd, &mut c.palette_size_8_uv_color, size),
        }
        for i in 0..onscreen_h {
            let last = m[i * STRIDE + onscreen_w - 1];
            m[i * STRIDE + onscreen_w..i * STRIDE + block_w].fill(last);
        }
        for i in onscreen_h..block_h {
            m.copy_within(
                (onscreen_h - 1) * STRIDE..(onscreen_h - 1) * STRIDE + block_w,
                i * STRIDE,
            );
        }
        Ok(())
    }

    fn angle_info(&mut self, mode: u8) -> Result<i32, Error> {
        if self.b.size >= BLOCK_8X8 && predict::is_directional(mode) {
            let i = usize::from(mode) - 1;
            Ok(self.sym(|c| &mut c.angle_delta[i])? as i32 - 3)
        } else {
            Ok(0)
        }
    }

    fn read_cfl_alphas(&mut self) -> Result<(), Error> {
        let signs = self.sym(|c| &mut c.cfl_sign)?;
        let (sign_u, sign_v) = ((signs + 1) / 3, (signs + 1) % 3);
        let mut alpha = |sign: usize, ctx: usize| -> Result<i32, Error> {
            if sign == 0 {
                return Ok(0);
            }
            let a = 1 + self.sym(|c| &mut c.cfl_alpha[ctx])? as i32;
            Ok(if sign == 1 { -a } else { a })
        };
        let u = alpha(sign_u, (sign_u.max(1) - 1) * 3 + sign_v)?;
        let v = alpha(sign_v, (sign_v.max(1) - 1) * 3 + sign_u)?;
        (self.b.cfl_alpha_u, self.b.cfl_alpha_v) = (u, v);
        Ok(())
    }

    fn intra_segment_id(&mut self) -> Result<(), Error> {
        if self.f.fh.segmentation.enabled {
            self.read_segment_id()?;
        }
        self.b.lossless = self.f.fh.lossless[self.b.segment_id];
        Ok(())
    }

    /// `read_segment_id()`.
    fn read_segment_id(&mut self) -> Result<(), Error> {
        let seg = &self.f.fh.segmentation;
        {
            let last = i32::from(seg.last_active_seg_id);
            let (row, col) = (self.b.row, self.b.col);
            let get = |s: &Self, r: usize, c: usize| i32::from(s.f.segment_ids[s.f.mi(r, c)]);
            let prev_ul = if self.b.avail_u && self.b.avail_l {
                get(self, row - 1, col - 1)
            } else {
                -1
            };
            let prev_u = if self.b.avail_u {
                get(self, row - 1, col)
            } else {
                -1
            };
            let prev_l = if self.b.avail_l {
                get(self, row, col - 1)
            } else {
                -1
            };
            let pred = if prev_u == -1 {
                prev_l.max(0)
            } else if prev_l == -1 || prev_ul == prev_u {
                prev_u
            } else {
                prev_l
            };
            let id = if self.b.skip {
                pred
            } else {
                let ctx = if prev_ul < 0 {
                    0
                } else if prev_ul == prev_u && prev_ul == prev_l {
                    2
                } else if prev_ul == prev_u || prev_ul == prev_l || prev_u == prev_l {
                    1
                } else {
                    0
                };
                let v = self.sym(|c| &mut c.segment_id[ctx])? as i32;
                neg_deinterleave(v, pred, last + 1)
            };
            if !(0..=last).contains(&id) {
                return Err(Error::Invalid("segment_id"));
            }
            self.b.segment_id = id as usize;
        }
        Ok(())
    }

    fn read_cdef(&mut self) -> Result<(), Error> {
        let fh = self.f.fh;
        if self.b.skip || fh.coded_lossless || !self.f.seq.enable_cdef || fh.allow_intrabc {
            return Ok(());
        }
        let (r, c) = (self.b.row >> 4, self.b.col >> 4);
        if self.f.cdef_idx[self.f.cdef_at(r, c)] == -1 {
            let idx = self.lit(u32::from(fh.cdef.bits))? as i8;
            let (w, h) = (self.b.bw4.div_ceil(16), self.b.bh4.div_ceil(16));
            for i in r..r + h {
                for j in c..c + w {
                    let at = self.f.cdef_at(i, j);
                    self.f.cdef_idx[at] = idx;
                }
            }
        }
        Ok(())
    }

    /// Reads `delta_q_abs` or `delta_lf_abs` and their extra bits; 0 when absent.
    fn read_delta(&mut self, cdf: impl FnOnce(&mut Cdfs) -> &mut [u16]) -> Result<i32, Error> {
        let mut abs = self.sym(cdf)? as i32;
        if abs == 3 {
            let n = self.lit(3)? + 1;
            abs = self.lit(n)? as i32 + (1 << n) + 1;
        }
        if abs != 0 && self.lit(1)? == 1 {
            abs = -abs;
        }
        Ok(abs)
    }

    fn read_delta_qindex(&mut self) -> Result<(), Error> {
        if (self.b.size == self.sb_size() && self.b.skip) || !self.read_deltas {
            return Ok(());
        }
        let d = self.read_delta(|c| &mut c.delta_q)?;
        if d != 0 {
            let res = u32::from(self.f.fh.delta_q_res);
            self.current_q_index = (self.current_q_index + (d << res)).clamp(1, 255);
        }
        Ok(())
    }

    fn read_delta_lf(&mut self) -> Result<(), Error> {
        let fh = self.f.fh;
        if (self.b.size == self.sb_size() && self.b.skip)
            || !self.read_deltas
            || !fh.delta_lf_present
        {
            return Ok(());
        }
        let count = match (fh.delta_lf_multi, self.f.num_planes > 1) {
            (false, _) => 1,
            (true, true) => 4,
            (true, false) => 2,
        };
        for i in 0..count {
            let d = if fh.delta_lf_multi {
                self.read_delta(|c| &mut c.delta_lf_multi[i])?
            } else {
                self.read_delta(|c| &mut c.delta_lf)?
            };
            if d != 0 {
                let res = u32::from(fh.delta_lf_res);
                self.delta_lf[i] = (self.delta_lf[i] + (d << res)).clamp(-63, 63);
            }
        }
        Ok(())
    }

    /// `read_block_tx_size()`: `TxSize`, and `InterTxSizes` over the block.
    fn read_block_tx_size(&mut self) -> Result<(), Error> {
        let b = &self.b;
        let (size, row, col, bw4, bh4) = (b.size, b.row, b.col, b.bw4, b.bh4);
        if self.f.fh.tx_mode == TxMode::Select
            && size > BLOCK_4X4
            && b.is_inter
            && !b.skip
            && !b.lossless
        {
            let max = usize::from(MAX_TX_SIZE_RECT[size]);
            let (w4, h4) = (
                usize::from(TX_WIDTH[max]) >> 2,
                usize::from(TX_HEIGHT[max]) >> 2,
            );
            for r in (row..row + bh4).step_by(h4) {
                for c in (col..col + bw4).step_by(w4) {
                    self.read_var_tx_size(r, c, max, 0)?;
                }
            }
            return Ok(());
        }
        let allow_select = !b.skip || !b.is_inter;
        self.read_tx_size(allow_select)?;
        if !allow_select {
            // The neighbours only read the size of the block.
            return Ok(());
        }
        let (start, stride) = (self.f.near(row, col), self.f.mi_stride);
        let tx = self.b.tx_size as u8;
        predict::fill_rect(&mut self.f.tx_sizes, start, stride, (bw4, bh4), tx);
        Ok(())
    }

    /// `read_var_tx_size()`: a transform size tree of an inter block.
    fn read_var_tx_size(
        &mut self,
        row: usize,
        col: usize,
        tx: usize,
        depth: usize,
    ) -> Result<(), Error> {
        if row >= self.f.mi_rows || col >= self.f.mi_cols {
            return Ok(());
        }
        let split = if tx == TX_4X4 || depth == MAX_VARTX_DEPTH {
            false
        } else {
            let above = self.above_tx_width(row, col) < usize::from(TX_WIDTH[tx]);
            let left = self.left_tx_height(row, col) < usize::from(TX_HEIGHT[tx]);
            let size = self.b.size;
            let bw = 4 * usize::from(NUM_4X4_BLOCKS_WIDE[size]);
            let bh = 4 * usize::from(NUM_4X4_BLOCKS_HIGH[size]);
            // find_tx_size() of a square: TX_4X4 to TX_64X64 are 0 to 4.
            let max_sq = (bw.max(bh).min(64).ilog2() - 2) as usize;
            let ctx = usize::from(usize::from(TX_SIZE_SQR_UP[tx]) != max_sq) * 3
                + (4 - max_sq) * 6
                + usize::from(above)
                + usize::from(left);
            self.sym(|c| &mut c.txfm_split[ctx])? == 1
        };
        let (w4, h4) = (
            usize::from(TX_WIDTH[tx]) >> 2,
            usize::from(TX_HEIGHT[tx]) >> 2,
        );
        if split {
            let sub = usize::from(SPLIT_TX_SIZE[tx]);
            let (step_w, step_h) = (
                usize::from(TX_WIDTH[sub]) >> 2,
                usize::from(TX_HEIGHT[sub]) >> 2,
            );
            for i in (0..h4).step_by(step_h) {
                for j in (0..w4).step_by(step_w) {
                    self.read_var_tx_size(row + i, col + j, sub, depth + 1)?;
                }
            }
        } else {
            // Units past the frame edge are written too: the arrays cover whole superblocks.
            for i in 0..h4 {
                let start = self.f.near(row + i, col);
                predict::fill(&mut self.f.tx_sizes[start..start + w4], tx as u8);
            }
            self.b.tx_size = tx;
        }
        Ok(())
    }

    /// `get_above_tx_width()`.
    fn above_tx_width(&self, row: usize, col: usize) -> usize {
        if row == self.b.row {
            if !self.b.avail_u {
                return 64;
            }
            let i = self.f.mi(row - 1, col);
            if self.f.skips[i] && self.f.is_inter(i) {
                return 4 * usize::from(NUM_4X4_BLOCKS_WIDE[self.f.mi_size(i)]);
            }
        }
        usize::from(TX_WIDTH[usize::from(self.f.tx_sizes[self.f.near(row - 1, col)])])
    }

    /// `get_left_tx_height()`.
    fn left_tx_height(&self, row: usize, col: usize) -> usize {
        if col == self.b.col {
            if !self.b.avail_l {
                return 64;
            }
            let i = self.f.mi(row, col - 1);
            if self.f.skips[i] && self.f.is_inter(i) {
                return 4 * usize::from(NUM_4X4_BLOCKS_HIGH[self.f.mi_size(i)]);
            }
        }
        usize::from(TX_HEIGHT[usize::from(self.f.tx_sizes[self.f.near(row, col - 1)])])
    }

    /// `read_tx_size( allowSelect )`.
    fn read_tx_size(&mut self, allow_select: bool) -> Result<(), Error> {
        let size = self.b.size;
        if self.b.lossless {
            self.b.tx_size = TX_4X4;
            return Ok(());
        }
        let max_rect = usize::from(MAX_TX_SIZE_RECT[size]);
        let max_depth = MAX_TX_DEPTH[size];
        self.b.tx_size = max_rect;
        if size > BLOCK_4X4 && allow_select && self.f.fh.tx_mode == TxMode::Select {
            let (row, col) = (self.b.row, self.b.col);
            let block = |i: usize| self.f.mi_size(i);
            let above_w = if self.b.avail_u {
                let i = self.f.mi(row - 1, col);
                if self.f.is_inter(i) {
                    4 * NUM_4X4_BLOCKS_WIDE[block(i)]
                } else {
                    self.above_tx_width(row, col) as u8
                }
            } else {
                0
            };
            let left_h = if self.b.avail_l {
                let i = self.f.mi(row, col - 1);
                if self.f.is_inter(i) {
                    4 * NUM_4X4_BLOCKS_HIGH[block(i)]
                } else {
                    self.left_tx_height(row, col) as u8
                }
            } else {
                0
            };
            let ctx = usize::from(above_w >= TX_WIDTH[max_rect])
                + usize::from(left_h >= TX_HEIGHT[max_rect]);
            let depth = match max_depth {
                4 => self.sym(|c| &mut c.tx_64x64[ctx])?,
                3 => self.sym(|c| &mut c.tx_32x32[ctx])?,
                2 => self.sym(|c| &mut c.tx_16x16[ctx])?,
                _ => self.sym(|c| &mut c.tx_8x8[ctx])?,
            };
            for _ in 0..depth {
                self.b.tx_size = usize::from(SPLIT_TX_SIZE[self.b.tx_size]);
            }
        }
        Ok(())
    }

    fn plane_sub(&self, plane: usize) -> (usize, usize) {
        self.f.sub(plane)
    }

    /// `get_plane_residual_size()`.
    fn residual_size(&self, size: usize, plane: usize) -> usize {
        let (sx, sy) = self.plane_sub(plane);
        usize::from(SUBSAMPLED_SIZE[size][sx][sy])
    }

    /// `get_tx_size()`.
    fn plane_tx_size(&self, plane: usize) -> usize {
        if plane == 0 {
            return self.b.tx_size;
        }
        let uv = usize::from(MAX_TX_SIZE_RECT[self.residual_size(self.b.size, plane)]);
        if TX_WIDTH[uv] == 64 || TX_HEIGHT[uv] == 64 {
            if TX_WIDTH[uv] == 16 {
                return TX_16X32;
            }
            if TX_HEIGHT[uv] == 16 {
                return TX_32X16;
            }
            return TX_32X32;
        }
        uv
    }

    /// [`residual`](Self::residual) of an inter block without one: only what its transform blocks leave
    /// to others.
    fn no_residual(&mut self) {
        let b = &self.b;
        let sb_mask = if self.f.seq.use_128x128_superblock {
            31
        } else {
            15
        };
        for plane in 0..1 + 2 * usize::from(b.has_chroma) {
            let (sx, sy) = self.plane_sub(plane);
            let tx = self.plane_tx_size(plane);
            let size = self.residual_size(b.size, plane);
            let w = usize::from(NUM_4X4_BLOCKS_WIDE[size]);
            let h = usize::from(NUM_4X4_BLOCKS_HIGH[size]);
            let (row, col) = (b.row >> sy, b.col >> sx);
            // Transform blocks that start past the frame are not decoded.
            let inside = |len: usize, end: usize, step: u8| {
                len.min(end.next_multiple_of(usize::from(step) >> 2))
            };
            let cols = inside(w, (self.f.mi_cols >> sx) - col, TX_WIDTH[tx]);
            let rows = inside(h, (self.f.mi_rows >> sy) - row, TX_HEIGHT[tx]);
            let (sub_row, sub_col) = ((b.row & sb_mask) >> sy, (b.col & sb_mask) >> sx);
            let bits = ((1 << cols) - 1) << (sub_col + 1);
            for row in &mut self.block_decoded[plane][sub_row + 1..][..rows] {
                *row |= bits;
            }
            if plane == 2 {
                continue;
            }
            let f = &mut *self.f;
            let start = (row - (f.mi_row0 >> sy)) * f.mi_stride + col - (f.mi_col0 >> sx);
            let edge = filter::EDGE_SIZES[tx];
            predict::fill_rect(&mut f.lf_sizes[plane], start, f.mi_stride, (w, h), edge);
        }
    }

    fn residual(&mut self) -> Result<(), Error> {
        let size = self.b.size;
        let bw = 4 * self.b.bw4;
        let bh = 4 * self.b.bh4;
        let width_chunks = (bw >> 6).max(1);
        let height_chunks = (bh >> 6).max(1);
        let size_chunk = if width_chunks > 1 || height_chunks > 1 {
            BLOCK_64X64
        } else {
            size
        };
        for chunk_y in 0..height_chunks {
            for chunk_x in 0..width_chunks {
                for plane in 0..1 + 2 * usize::from(self.b.has_chroma) {
                    let tx = if self.b.lossless {
                        TX_4X4
                    } else {
                        self.plane_tx_size(plane)
                    };
                    let step_x = usize::from(TX_WIDTH[tx]) >> 2;
                    let step_y = usize::from(TX_HEIGHT[tx]) >> 2;
                    let plane_size = self.residual_size(size_chunk, plane);
                    let num4x4_w = usize::from(NUM_4X4_BLOCKS_WIDE[plane_size]);
                    let num4x4_h = usize::from(NUM_4X4_BLOCKS_HIGH[plane_size]);
                    let (sx, sy) = self.plane_sub(plane);
                    if self.b.is_inter && !self.b.lossless && plane == 0 {
                        let x = (self.b.col + (chunk_x << 4)) * 4;
                        let y = (self.b.row + (chunk_y << 4)) * 4;
                        self.transform_tree(x, y, num4x4_w * 4, num4x4_h * 4)?;
                        continue;
                    }
                    let base_x = (self.b.col >> sx) * 4;
                    let base_y = (self.b.row >> sy) * 4;
                    let (x0, y0) = ((chunk_x << 4) >> sx, (chunk_y << 4) >> sy);
                    if num4x4_w <= step_x && num4x4_h <= step_y {
                        // One transform block, the most common case: without the loops.
                        self.transform_block(plane, base_x, base_y, tx, x0, y0)?;
                        continue;
                    }
                    for y in (0..num4x4_h).step_by(step_y) {
                        for x in (0..num4x4_w).step_by(step_x) {
                            self.transform_block(plane, base_x, base_y, tx, x + x0, y + y0)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// `transform_tree()`: the luma transform blocks of an inter block, per `InterTxSizes`.
    fn transform_tree(&mut self, x: usize, y: usize, w: usize, h: usize) -> Result<(), Error> {
        if x >= self.f.mi_cols * 4 || y >= self.f.mi_rows * 4 {
            return Ok(());
        }
        let luma = usize::from(self.f.tx_sizes[self.f.near(y >> 2, x >> 2)]);
        if w <= usize::from(TX_WIDTH[luma]) && h <= usize::from(TX_HEIGHT[luma]) {
            // find_tx_size()
            if w == usize::from(TX_WIDTH[luma]) && h == usize::from(TX_HEIGHT[luma]) {
                return self.transform_block(0, x, y, luma, 0, 0);
            }
            let tx = (0..TX_WIDTH.len())
                .find(|&t| usize::from(TX_WIDTH[t]) == w && usize::from(TX_HEIGHT[t]) == h)
                .ok_or(Error::Invalid("transform tree size"))?;
            return self.transform_block(0, x, y, tx, 0, 0);
        }
        if w > h {
            self.transform_tree(x, y, w / 2, h)?;
            self.transform_tree(x + w / 2, y, w / 2, h)
        } else if w < h {
            self.transform_tree(x, y, w, h / 2)?;
            self.transform_tree(x, y + h / 2, w, h / 2)
        } else {
            self.transform_tree(x, y, w / 2, h / 2)?;
            self.transform_tree(x + w / 2, y, w / 2, h / 2)?;
            self.transform_tree(x, y + h / 2, w / 2, h / 2)?;
            self.transform_tree(x + w / 2, y + h / 2, w / 2, h / 2)
        }
    }

    /// The prediction of an intra block copy block (`compute_prediction()`): every plane copies
    /// the block's own motion vector, since all its neighbours are intra blocks.
    fn predict_intrabc(&mut self) {
        let b = &self.b;
        let bd = self.f.bit_depth;
        // Rounding variables of single prediction.
        let rounds = if bd == 12 { [5, 9] } else { [3, 11] };
        let max = (1 << bd) - 1;
        for plane in 0..1 + 2 * usize::from(b.has_chroma) {
            let plane_size = self.residual_size(b.size, plane);
            let w = 4 * usize::from(NUM_4X4_BLOCKS_WIDE[plane_size]);
            let h = 4 * usize::from(NUM_4X4_BLOCKS_HIGH[plane_size]);
            let (sx, sy) = self.plane_sub(plane);
            let (x, y) = ((b.col >> sx) * 4, (b.row >> sy) * 4);
            // The motion vector scaling process with the current frame as reference: no
            // scaling, positions in 1/1024 samples.
            let pos = |base: usize, mv: i32, sub: usize| {
                ((((base as i32) << 4) + ((2 * mv) >> sub)) << 6) + 32
            };
            // The block is in the tile (intrabc_mv()).
            let (x0, y0) = ((self.col_start * 4) >> sx, (self.row_start * 4) >> sy);
            let last_x = ((self.col_end * 4) >> sx) as i32 - x0 as i32 - 1;
            let last_y = ((self.row_end * 4) >> sy) as i32 - y0 as i32 - 1;
            let (src_x, src_y) = (pos(x - x0, b.mv[0][1], sx), pos(y - y0, b.mv[0][0], sy));
            let src = &mut self.f.planes[plane];
            let start = src.idx(x0, y0);
            if (src_x | src_y) & 1023 == 32 {
                // Whole samples: a copy.
                let from = start + (src_y >> 10) as usize * src.stride + (src_x >> 10) as usize;
                let to = src.idx(x, y);
                for i in 0..h {
                    let from = from + i * src.stride;
                    src.data.copy_within(from..from + w, to + i * src.stride);
                }
                continue;
            }
            let mut tmp = std::mem::take(&mut self.inter_tmp);
            let mut pred = std::mem::take(&mut self.inter_pred);
            {
                let src = &self.f.planes[plane];
                predict::block_inter_into(
                    &src.data[start..],
                    src.stride,
                    last_x,
                    last_y,
                    src_x,
                    src_y,
                    1 << 10,
                    1 << 10,
                    w,
                    h,
                    [usize::from(BILINEAR); 2],
                    rounds,
                    &mut tmp,
                    &mut pred,
                );
            }
            let out = &mut self.f.planes[plane];
            for i in 0..h {
                for j in 0..w {
                    out.set(x + j, y + i, pred[i * w + j].clamp(0, max));
                }
            }
            self.inter_tmp = tmp;
            self.inter_pred = pred;
        }
    }

    fn filter_type(&self, plane: usize) -> bool {
        let b = &self.b;
        let (sx, sy) = (self.f.sub_x == 1, self.f.sub_y == 1);
        let smooth = |r: usize, c: usize| {
            let i = self.f.near(r, c);
            if plane == 0 {
                is_smooth(self.f.y_mode(i))
            } else {
                (self.f.fh.is_intra() && !self.f.fh.allow_intrabc
                    || self.f.units[i].refs[0] <= INTRA_FRAME)
                    && is_smooth(self.f.uv_modes[i])
            }
        };
        let mut above = false;
        if if plane == 0 {
            b.avail_u
        } else {
            b.avail_u_chroma
        } {
            let (mut r, mut c) = (b.row - 1, b.col);
            if plane > 0 {
                if sx && b.col & 1 == 0 {
                    c += 1;
                }
                if sy && b.row & 1 == 1 {
                    r -= 1;
                }
            }
            above = smooth(r, c);
        }
        let mut left = false;
        if if plane == 0 {
            b.avail_l
        } else {
            b.avail_l_chroma
        } {
            let (mut r, mut c) = (b.row, b.col - 1);
            if plane > 0 {
                if sx && b.col & 1 == 1 {
                    c -= 1;
                }
                if sy && b.row & 1 == 0 {
                    r += 1;
                }
            }
            left = smooth(r, c);
        }
        above || left
    }

    fn transform_block(
        &mut self,
        plane: usize,
        base_x: usize,
        base_y: usize,
        tx: usize,
        x: usize,
        y: usize,
    ) -> Result<(), Error> {
        let start_x = base_x + 4 * x;
        let start_y = base_y + 4 * y;
        let (sx, sy) = self.plane_sub(plane);
        let row = (start_y << sy) >> 2;
        let col = (start_x << sx) >> 2;
        let sb_mask = if self.f.seq.use_128x128_superblock {
            31
        } else {
            15
        };
        let (sub_row, sub_col) = ((row & sb_mask) >> sy, (col & sb_mask) >> sx);
        let step_x = usize::from(TX_WIDTH[tx]) >> 2;
        let step_y = usize::from(TX_HEIGHT[tx]) >> 2;
        let max_x = (self.f.mi_cols * 4) >> sx;
        let max_y = (self.f.mi_rows * 4) >> sy;
        if start_x >= max_x || start_y >= max_y {
            return Ok(());
        }
        let b = &self.b;
        let palette = if plane == 0 {
            b.palette_size_y
        } else {
            b.palette_size_uv
        };
        let is_made = plane == 0 || !self.f.luma_alone;
        if b.is_inter || !is_made {
            // Predicted with the whole block, before its residual, or not at all.
        } else if palette > 0 {
            // The palette prediction process.
            let colors = match plane {
                0 => &b.palette_y,
                1 => &b.palette_u,
                _ => &b.palette_v,
            };
            let map = &self.color_maps[usize::from(plane > 0)];
            let (w, h) = (usize::from(TX_WIDTH[tx]), usize::from(TX_HEIGHT[tx]));
            let map = map[y * 4 * 64 + x * 4..]
                .chunks(64)
                .take(h)
                .map(|row| &row[..w]);
            if let Some(queue) = &mut self.queue {
                queue.row.batch.indices.extend(map.flatten());
                queue.row.batch.ops.push(Op::Palette {
                    plane: plane as u8,
                    x: start_x as u16,
                    y: start_y as u16,
                    w: w as u8,
                    h: h as u8,
                    colors: *colors,
                });
            } else {
                let out = &mut self.f.planes[plane];
                paint::palette(out, (start_x, start_y), w, map, colors);
            }
        } else {
            self.predict(plane, start_x, start_y, tx, x, y, max_x, max_y);
        }
        if plane == 0 {
            self.b.max_luma_w = start_x + step_x * 4;
            self.b.max_luma_h = start_y + step_y * 4;
        }
        if !self.b.skip {
            let residual = self.coeffs(plane, start_x, start_y, tx)?;
            if residual.eob > 0 {
                if is_made {
                    self.reconstruct(&residual);
                } else {
                    self.forget(&residual);
                }
            }
        }
        let bits = ((1 << step_x) - 1) << (sub_col + 1);
        for row in &mut self.block_decoded[plane][sub_row + 1..sub_row + 1 + step_y] {
            *row |= bits;
        }
        if plane == 2 {
            return Ok(());
        }
        let stride = self.f.mi_stride;
        let (row0, col0) = (self.f.mi_row0 >> sy, self.f.mi_col0 >> sx);
        let row = ((row >> sy) - row0) & (self.f.mi_mask >> sy);
        let start = row * stride + (col >> sx) - col0;
        let size = filter::EDGE_SIZES[tx];
        predict::fill_rect(
            &mut self.f.lf_sizes[plane],
            start,
            stride,
            (step_x, step_y),
            size,
        );
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn predict(
        &mut self,
        plane: usize,
        start_x: usize,
        start_y: usize,
        tx: usize,
        x: usize,
        y: usize,
        max_x: usize,
        max_y: usize,
    ) {
        let b = &self.b;
        let is_cfl = plane > 0 && b.uv_mode == UV_CFL_PRED;
        let mode = match plane {
            0 => b.y_mode,
            _ if is_cfl => DC_PRED,
            _ => b.uv_mode,
        };
        let (sx, sy) = self.plane_sub(plane);
        let sb_mask = if self.f.seq.use_128x128_superblock {
            31
        } else {
            15
        };
        let (sub_row, sub_col) = (
            (((start_y << sy) >> 2) & sb_mask) >> sy,
            (((start_x << sx) >> 2) & sb_mask) >> sx,
        );
        let step_x = usize::from(TX_WIDTH[tx]) >> 2;
        let step_y = usize::from(TX_HEIGHT[tx]) >> 2;
        let flags = &self.block_decoded[plane];
        let intra = IntraBlock {
            x: start_x,
            y: start_y,
            log2w: u32::from(TX_WIDTH_LOG2[tx]),
            log2h: u32::from(TX_HEIGHT_LOG2[tx]),
            have_left: (if plane == 0 {
                b.avail_l
            } else {
                b.avail_l_chroma
            }) || x > 0,
            have_above: (if plane == 0 {
                b.avail_u
            } else {
                b.avail_u_chroma
            }) || y > 0,
            have_above_right: flags[sub_row] >> (sub_col + step_x + 1) & 1 != 0,
            have_below_left: flags[sub_row + step_y + 1] & 1 << sub_col != 0,
            mode,
            angle_delta: if plane == 0 {
                b.angle_delta_y
            } else {
                b.angle_delta_uv
            },
            filter_intra_mode: if plane == 0 {
                b.filter_intra_mode
            } else {
                None
            },
            edge_filter: self.f.seq.enable_intra_edge_filter,
            // Only directional prediction reads it.
            smooth_neighbour: self.f.seq.enable_intra_edge_filter
                && predict::is_directional(mode)
                && (plane > 0 || b.filter_intra_mode.is_none())
                && self.filter_type(plane),
            max_x: max_x - 1,
            max_y: max_y - 1,
            bit_depth: self.f.bit_depth,
        };
        let cfl = is_cfl.then_some(Cfl {
            plane: plane as u8,
            x: start_x as u16,
            y: start_y as u16,
            tx: tx as u8,
            alpha: if plane == 1 {
                b.cfl_alpha_u as i8
            } else {
                b.cfl_alpha_v as i8
            },
            luma_end: (b.max_luma_w as u32, b.max_luma_h as u32),
        });
        if let Some(queue) = &mut self.queue {
            queue
                .row
                .batch
                .ops
                .push(Op::Intra(plane as u8, Intra::of(&intra)));
            queue.row.batch.ops.extend(cfl.map(Op::Cfl));
            return;
        }
        predict::predict_intra(&mut self.f.planes[plane], &intra, &mut self.paint.intra);
        if let Some(cfl) = cfl {
            self.paint.cfl(&mut self.f.planes, &cfl);
        }
    }

    /// Clears the coefficients that were just read, which are to be 0 before the next ones.
    fn forget(&mut self, residual: &Residual) {
        let tx = usize::from(residual.tx);
        let (bwl, bhl) = (TX_WIDTH_LOG2[tx].min(5), TX_HEIGHT_LOG2[tx].min(5));
        for &at in &self.nonzero[..usize::from(residual.count)] {
            let pos = at & POSITION;
            if residual.narrow {
                let at = (pos & ((1 << bwl) - 1)) << bhl | pos >> bwl;
                self.paint.coefs_narrow[usize::from(at)] = 0;
            } else {
                self.paint.dequant[usize::from(pos)] = 0;
            }
        }
    }

    /// Adds the residual whose coefficients were just read.
    fn reconstruct(&mut self, residual: &Residual) {
        let Some(queue) = &mut self.queue else {
            let out = &mut self.f.planes[usize::from(residual.plane)];
            let out = mc::corner(out, residual.x.into(), residual.y.into());
            self.paint.residual(out, residual);
            return;
        };
        // Only the samples of the block, whose prediction needs no other ones.
        let coefs = if self.b.is_inter && self.b.ref_frame[1] != INTRA_FRAME {
            queue.row.moves.ops.push(mc::Move::Residual(*residual));
            &mut queue.row.moves.coefs
        } else {
            queue.row.batch.ops.push(Op::Residual(*residual));
            &mut queue.row.batch.coefs
        };
        let tx = usize::from(residual.tx);
        let (bwl, bhl) = (TX_WIDTH_LOG2[tx].min(5), TX_HEIGHT_LOG2[tx].min(5));
        let positions = self.nonzero[..usize::from(residual.count)].iter();
        let positions = positions.map(|&at| at & POSITION);
        if residual.narrow {
            coefs.narrow.extend(positions.map(|pos| {
                let at = (pos & ((1 << bwl) - 1)) << bhl | pos >> bwl;
                let coef = &mut self.paint.coefs_narrow[usize::from(at)];
                (at, std::mem::take(coef))
            }));
        } else {
            coefs.wide.extend(positions.map(|pos| {
                let coef = &mut self.paint.dequant[usize::from(pos)];
                (pos, std::mem::take(coef))
            }));
        }
    }

    /// `get_tx_set()`.
    fn tx_set(&self, tx: usize) -> usize {
        let (sqr, sqr_up) = (TX_SIZE_SQR[tx], TX_SIZE_SQR_UP[tx]);
        if sqr_up > 3 {
            0
        } else if self.b.is_inter {
            if self.f.fh.reduced_tx_set || sqr_up == 3 {
                3
            } else if sqr == 2 {
                2
            } else {
                1
            }
        } else if sqr_up == 3 {
            0
        } else if self.f.fh.reduced_tx_set || sqr == 2 {
            2
        } else {
            1
        }
    }

    /// `get_qindex()`.
    fn qindex(&self, ignore_delta_q: bool, segment_id: usize) -> i32 {
        let fh = self.f.fh;
        let base = i32::from(fh.quantization.base_q_idx);
        let use_delta = !ignore_delta_q && fh.delta_q_present;
        if self.seg_feature_active(segment_id, SEG_LVL_ALT_Q) {
            let data = i32::from(fh.segmentation.feature_data[segment_id][SEG_LVL_ALT_Q]);
            ((if use_delta {
                self.current_q_index
            } else {
                base
            }) + data)
                .clamp(0, 255)
        } else if use_delta {
            self.current_q_index
        } else {
            base
        }
    }

    /// `transform_type()`: the luma transform type.
    fn transform_type(&mut self, x4: usize, y4: usize, tx: usize) -> Result<u8, Error> {
        let set = self.tx_set(tx);
        let seg = &self.f.fh.segmentation;
        let q = if seg.enabled {
            self.qindex(true, self.b.segment_id)
        } else {
            i32::from(self.f.fh.quantization.base_q_idx)
        };
        let tx_type = if set > 0 && q > 0 && self.b.is_inter {
            let sqr = usize::from(TX_SIZE_SQR[tx]);
            match set {
                1 => TX_TYPE_INTER_INV_SET1[self.sym(|c| &mut c.inter_tx_type_set1[sqr])?],
                2 => TX_TYPE_INTER_INV_SET2[self.sym(|c| &mut c.inter_tx_type_set2)?],
                _ => TX_TYPE_INTER_INV_SET3[self.sym(|c| &mut c.inter_tx_type_set3[sqr])?],
            }
        } else if set > 0 && q > 0 {
            let dir = match self.b.filter_intra_mode {
                Some(m) => FILTER_INTRA_MODE_TO_INTRA_DIR[usize::from(m)],
                None => self.b.y_mode,
            };
            let (sqr, dir) = (usize::from(TX_SIZE_SQR[tx]), usize::from(dir));
            if set == 1 {
                TX_TYPE_INTRA_INV_SET1[self.sym(|c| &mut c.intra_tx_type_set1[sqr][dir])?]
            } else {
                TX_TYPE_INTRA_INV_SET2[self.sym(|c| &mut c.intra_tx_type_set2[sqr][dir])?]
            }
        } else {
            DCT_DCT
        };
        // The chroma of inter blocks reads it again. The array starts with `DCT_DCT`.
        if self.b.is_inter && tx_type != DCT_DCT {
            let (w4, h4) = (
                usize::from(TX_WIDTH[tx]) >> 2,
                usize::from(TX_HEIGHT[tx]) >> 2,
            );
            let (start, stride) = (self.f.mi(y4, x4), self.f.mi_stride);
            predict::fill_rect(&mut self.f.tx_types, start, stride, (w4, h4), tx_type);
        }
        Ok(tx_type)
    }

    /// `compute_tx_type()` of a chroma transform block.
    fn chroma_tx_type(&self, tx: usize, x4: usize, y4: usize) -> u8 {
        if self.b.lossless || TX_SIZE_SQR_UP[tx] > 3 {
            return DCT_DCT;
        }
        if self.b.is_inter {
            // The luma transform type at the same place.
            let x = self.b.col.max(x4 << self.f.sub_x);
            let y = self.b.row.max(y4 << self.f.sub_y);
            let tx_type = self.f.tx_types[self.f.near(y, x)];
            return if TX_TYPE_IN_SET_INTER[self.tx_set(tx)][usize::from(tx_type)] == 1 {
                tx_type
            } else {
                DCT_DCT
            };
        }
        let tx_type = MODE_TO_TXFM[usize::from(self.b.uv_mode)];
        if TX_TYPE_IN_SET_INTRA[self.tx_set(tx)][usize::from(tx_type)] == 1 {
            tx_type
        } else {
            DCT_DCT
        }
    }

    /// `coeffs()`: leaves the coefficients in `paint`.
    fn coeffs(
        &mut self,
        plane: usize,
        start_x: usize,
        start_y: usize,
        tx: usize,
    ) -> Result<Residual, Error> {
        let (x4, y4) = (start_x >> 2, start_y >> 2);
        let (w4, h4) = (
            usize::from(TX_WIDTH[tx]) >> 2,
            usize::from(TX_HEIGHT[tx]) >> 2,
        );
        let tx_ctx = usize::from(TX_SIZE_SQR[tx] + TX_SIZE_SQR_UP[tx]).div_ceil(2);
        let ptype = usize::from(plane > 0);
        let mut eob = 0;
        let mut cul_level = 0u32;
        let mut dc_category = 0u8;
        let mut tx_type = DCT_DCT;
        // Rows and columns that hold coefficients.
        let (mut rows, mut cols) = (0, 0);
        let (mut count, mut narrow) = (0, false);
        let around = self.contexts_around(plane, x4, y4, w4, h4);
        let ctx = self.all_zero_ctx(plane, tx, around);
        if self.sym(|c| &mut c.txb_skip[tx_ctx][ctx])? == 0 {
            // Lossless blocks and those over 32 samples have no type to read: `DCT_DCT`.
            tx_type = if plane == 0 {
                self.transform_type(x4, y4, tx)?
            } else {
                self.chroma_tx_type(tx, x4, y4)
            };
            let class = tx_class(tx_type);
            let scan = scan(tx, tx_type);
            let multisize = u32::from(TX_WIDTH_LOG2[tx].min(5) + TX_HEIGHT_LOG2[tx].min(5)) - 4;
            let ctx = usize::from(class != TX_CLASS_2D);
            let eob_pt = 1 + match multisize {
                0 => self.sym(|c| &mut c.eob_pt_16[ptype][ctx])?,
                1 => self.sym(|c| &mut c.eob_pt_32[ptype][ctx])?,
                2 => self.sym(|c| &mut c.eob_pt_64[ptype][ctx])?,
                3 => self.sym(|c| &mut c.eob_pt_128[ptype][ctx])?,
                4 => self.sym(|c| &mut c.eob_pt_256[ptype][ctx])?,
                5 => self.sym(|c| &mut c.eob_pt_512[ptype])?,
                _ => self.sym(|c| &mut c.eob_pt_1024[ptype])?,
            };
            eob = if eob_pt < 2 {
                eob_pt
            } else {
                (1 << (eob_pt - 2)) + 1
            };
            if eob_pt >= 3 {
                if self.sym(|c| &mut c.eob_extra[tx_ctx][ptype][eob_pt - 3])? == 1 {
                    eob += 1 << (eob_pt - 3);
                }
                for i in 1..eob_pt - 2 {
                    if self.lit(1)? == 1 {
                        eob += 1 << (eob_pt - 3 - i);
                    }
                }
            }
            let bwl = u32::from(TX_WIDTH_LOG2[usize::from(ADJUSTED_TX_SIZE[tx])]);
            let dc_ctx = dc_sign_ctx(around);
            let eob_ctx = self.coeff_base_eob_ctx(tx, eob - 1);
            let dq = self.dequantizer(plane, tx, tx_type);
            narrow = !self.b.lossless;
            let bhl = u32::from(TX_HEIGHT_LOG2[tx].min(5));
            let cdf = &mut *self.cdf;
            let br = &mut cdf.coeff_br[tx_ctx.min(3)][ptype];
            let eob_cdf = &mut cdf.coeff_base_eob[tx_ctx][ptype][eob_ctx];
            let nonzero = &mut *self.nonzero;
            let mut sd = self.sd.clone();
            if eob == 1 {
                // Only a DC, as in many blocks: nothing to call.
                nonzero[0] = (last_level(&mut sd, eob_cdf, &mut br[0]) as u16) << 10;
                count = 1;
            } else {
                let reader = LevelReader {
                    sd,
                    base: &mut cdf.coeff_base[tx_ctx][ptype],
                    br,
                    levels: &mut self.levels,
                    places: scan_places(tx),
                    bwl,
                };
                let scan = &scan[..eob];
                (count, sd) = match class {
                    TX_CLASS_2D => reader.read::<TX_CLASS_2D>(scan, eob_cdf, nonzero),
                    TX_CLASS_HORIZ => reader.read::<TX_CLASS_HORIZ>(scan, eob_cdf, nonzero),
                    _ => reader.read::<TX_CLASS_VERT>(scan, eob_cdf, nonzero),
                };
            }
            count = count.min(1024);
            // Signs and the rest of the levels, in scan order. The first position of every scan is
            // the DC, whose sign has a context.
            let mut listed = &nonzero[..count];
            let mut signs = Signs {
                dq,
                bwl,
                bhl,
                left: transform::narrow_sum(tx_type),
                sum: 0,
                rows: 1,
                positions: 0,
            };
            let last = listed.split_last().filter(|(at, _)| **at & POSITION == 0);
            if let Some((&at, others)) = last {
                listed = others;
                let sign = sd.symbol(&mut cdf.dc_sign[ptype][dc_ctx]) == 1;
                let step = signs.dq.step(signs.dq.dc_q, 0);
                let (level, value) = signs.dq.value(&mut sd, at >> 10, step, sign)?;
                signs.sum = level;
                if level > 0 {
                    dc_category = if sign { 1 } else { 2 };
                }
                let coef = if sign { -(value as i32) } else { value as i32 };
                if size_of::<S>() == 2 {
                    narrow &= value <= signs.left;
                    signs.left = signs.left.saturating_sub(value);
                }
                if narrow {
                    self.paint.coefs_narrow[0] = coef as i16;
                } else {
                    self.paint.dequant[0] = coef;
                }
            }
            if listed.is_empty() {
                // Only a DC, as in many blocks: nothing to call, and one level to clear.
                self.levels[0] = 0;
            } else {
                if narrow {
                    let coefs = &mut *self.paint.coefs_narrow;
                    let too_large =
                        signs.read::<i16>(&mut sd, listed, coefs, size_of::<S>() == 2)?;
                    if let Some((rest, pos, coef)) = too_large {
                        let before = nonzero[rest + 1..count].iter().map(|&at| at & POSITION);
                        self.paint.widen(before, bwl, bhl);
                        self.paint.dequant[pos] = coef;
                        narrow = false;
                        listed = &listed[..rest];
                    }
                }
                if !narrow {
                    let coefs = self
                        .paint
                        .dequant
                        .first_chunk_mut()
                        .expect("1024 coefficients");
                    signs.read::<i32>(&mut sd, listed, coefs, false)?;
                }
                // Sizes known by the compiler: most blocks are small, and a call would cost more.
                if signs.rows <= 4 {
                    self.levels[..4 * LEVEL_STRIDE].fill(0);
                } else if signs.rows <= 8 {
                    self.levels[..8 * LEVEL_STRIDE].fill(0);
                } else {
                    self.levels[..signs.rows.min(32) * LEVEL_STRIDE].fill(0);
                }
            }
            cul_level = signs.sum;
            rows = signs.rows;
            cols = ((signs.positions & ((1 << bwl) - 1)) + 1).next_power_of_two();
            self.sd = sd;
            cul_level = cul_level.min(63);
        }
        let context = cul_level as u8 | dc_category << 6;
        predict::fill(&mut self.above_coefs[plane][x4..x4 + w4], context);
        predict::fill(&mut self.left_coefs[plane][y4..y4 + h4], context);
        Ok(Residual {
            plane: plane as u8,
            x: start_x as u16,
            y: start_y as u16,
            tx: tx as u8,
            tx_type,
            lossless: self.b.lossless,
            narrow,
            eob: eob as u16,
            rows: rows as u8,
            cols: cols as u8,
            count: count as u16,
        })
    }

    /// The contexts that the blocks above and on the left of a transform block have left, a byte
    /// for each of their 4 samples, 0 past the block and the frame.
    #[inline(always)]
    fn contexts_around(
        &self,
        plane: usize,
        x4: usize,
        y4: usize,
        w4: usize,
        h4: usize,
    ) -> [u128; 2] {
        let (sx, sy) = self.plane_sub(plane);
        // A transform block has at most 16 of them, and more follow those of the frame. Loops
        // on so few bytes cost branches that no predictor knows.
        let read = |contexts: &[u8], at: usize, n: usize| {
            let bytes = contexts[at..].first_chunk().expect("16 contexts");
            u128::from_le_bytes(*bytes) & FIRST_BYTES[n]
        };
        [
            read(
                &self.above_coefs[plane],
                x4,
                w4.min((self.f.mi_cols >> sx) - x4),
            ),
            read(
                &self.left_coefs[plane],
                y4,
                h4.min((self.f.mi_rows >> sy) - y4),
            ),
        ]
    }

    /// The context of `all_zero` (§8.3.2), from [`contexts_around`](Self::contexts_around).
    fn all_zero_ctx(&self, plane: usize, tx: usize, around: [u128; 2]) -> usize {
        let (w, h) = (usize::from(TX_WIDTH[tx]), usize::from(TX_HEIGHT[tx]));
        let bsize = self.residual_size(self.b.size, plane);
        let bw = 4 * usize::from(NUM_4X4_BLOCKS_WIDE[bsize]);
        let bh = 4 * usize::from(NUM_4X4_BLOCKS_HIGH[bsize]);
        if plane == 0 {
            if bw == w && bh == h {
                return 0;
            }
            // Whether the highest level is 0, at most 3 or more.
            let [above, left] = around.map(|contexts| {
                let any = |bits: u8| contexts & u128::from_ne_bytes([bits; 16]) != 0;
                usize::from(any(0x3F)) + usize::from(any(0x3C))
            });
            [[1, 2, 3], [2, 4, 5], [3, 5, 6]][above][left]
        } else {
            let [above, left] = around.map(|contexts| usize::from(contexts != 0));
            7 + above + left + if bw * bh > w * h { 3 } else { 0 }
        }
    }

    fn coeff_base_eob_ctx(&self, tx: usize, c: usize) -> usize {
        let adj = usize::from(ADJUSTED_TX_SIZE[tx]);
        let area = usize::from(TX_HEIGHT[adj]) << TX_WIDTH_LOG2[adj];
        if c == 0 {
            0
        } else if c <= area / 8 {
            1
        } else if c <= area / 4 {
            2
        } else {
            3
        }
    }

    /// The dequantization functions (§7.12.3) for a transform block.
    fn dequantizer(&self, plane: usize, tx: usize, tx_type: u8) -> Dequantizer {
        let bd = self.f.bit_depth;
        let q = &self.f.fh.quantization;
        let (dc_delta, ac_delta) = match plane {
            0 => (q.delta_q_y_dc, 0),
            1 => (q.delta_q_u_dc, q.delta_q_u_ac),
            _ => (q.delta_q_v_dc, q.delta_q_v_ac),
        };
        let qindex = self.qindex(false, self.b.segment_id);
        let table = ((bd - 8) >> 1) as usize;
        let lookup = |t: &[[u16; 256]; 3], delta: i8| {
            u32::from(t[table][(qindex + i32::from(delta)).clamp(0, 255) as usize])
        };
        // The quantizer matrix of the block (§7.12.3): none at SegQMLevel 15, which lossless
        // segments get, nor for the identity transforms (PlaneTxType >= IDTX).
        let matrix = match q.qmatrix {
            Some(levels) if !self.b.lossless && levels[plane] < 15 && tx_type < IDTX => Some(
                &QUANTIZER_MATRIX[usize::from(levels[plane])][usize::from(plane > 0)]
                    [usize::from(QM_OFFSET[tx])..],
            ),
            _ => None,
        };
        Dequantizer {
            dc_q: lookup(&DC_QLOOKUP, dc_delta),
            ac_q: lookup(&AC_QLOOKUP, ac_delta),
            matrix,
            shift: match tx {
                3 | 9 | 10 | 17 | 18 => 1,
                4 | 11 | 12 => 2,
                _ => 0,
            },
            limit: 1 << (7 + bd),
        }
    }
}

/// `get_palette_color_context()`: from the colors on the left, above and between them (3 bits each,
/// from the lowest), all the colors, the most likely first (3 bits each too), then the context.
static COLOR_CONTEXTS: [u32; 512] = {
    let mut contexts = [0; 512];
    let mut i = 0;
    while i < 512 {
        let (left, top, corner) = (i as u32 & 7, i as u32 >> 3 & 7, i as u32 >> 6);
        let (context, known) = if left == top {
            if corner == top {
                (4, [top, top, top])
            } else {
                (3, [top, corner, corner])
            }
        } else if corner == top {
            (2, [top, left, left])
        } else if corner == left {
            (2, [left, top, top])
        } else if left < top {
            (1, [left, top, corner])
        } else {
            (1, [top, left, corner])
        };
        let mut order = context;
        // From the last: the other colors, in order, then those known.
        let mut color = 8;
        while color > 0 {
            color -= 1;
            if color != known[0] && color != known[1] && color != known[2] {
                order = order << 3 | color;
            }
        }
        if known[2] != known[1] {
            order = order << 3 | known[2];
        }
        if known[1] != known[0] {
            order = order << 3 | known[1];
        }
        contexts[i] = order << 3 | known[0];
        i += 1;
    }
    contexts
};

/// Reads the color indices of a palette block after the first, diagonal by diagonal.
fn color_indices<const L: usize>(
    map: &mut [u8],
    sd: &mut SymbolDecoder<'_>,
    cdfs: &mut [[u16; L]; 5],
    (w, h): (usize, usize),
) {
    const STRIDE: usize = 64;
    let map: &mut [u8; STRIDE * STRIDE] = map.first_chunk_mut().expect("a map of 64 rows");
    // Indices never leave the map: `%` only tells the compiler.
    let at = |i: usize| i % (STRIDE * STRIDE);
    let color = |order: u32, symbol: usize| (order >> (3 * symbol) & 7) as u8;
    let order = |left: u8, top: u8, corner: u8| {
        let colors = usize::from(left) | usize::from(top) << 3 | usize::from(corner) << 6;
        COLOR_CONTEXTS[colors & 511]
    };
    for i in 1..h + w - 1 {
        let (low, high) = (i.saturating_sub(h - 1), i.min(w - 1));
        let mut to = (i - high) * STRIDE + high;
        if i == high {
            let left = map[at(to - 1)];
            map[at(to)] = color(
                order(left, left, left),
                sd.symbol_likely_first(&mut cdfs[0]),
            );
            to += STRIDE - 1;
        }
        for _ in low.max(1)..(high + 1).min(i) {
            let (left, top) = (map[at(to - 1)], map[at(to - STRIDE)]);
            let order = order(left, top, map[at(to - STRIDE - 1)]);
            map[at(to)] = color(
                order,
                sd.symbol_likely_first(&mut cdfs[(order >> 24) as usize]),
            );
            to += STRIDE - 1;
        }
        if low == 0 {
            let top = map[at(to - STRIDE)];
            map[at(to)] = color(order(top, top, top), sd.symbol_likely_first(&mut cdfs[0]));
        }
    }
}

struct Dequantizer {
    dc_q: u32,
    ac_q: u32,
    matrix: Option<&'static [u8]>,
    /// log2 of dqDenom, which divides a positive value.
    shift: u32,
    limit: u32,
}

impl Dequantizer {
    /// `step`, which is `dc_q` or `ac_q`, for the coefficient at `pos`.
    #[inline(always)]
    fn step(&self, step: u32, pos: usize) -> u32 {
        match self.matrix {
            Some(matrix) => (step * u32::from(matrix[pos]) + 16) >> 5,
            None => step,
        }
    }

    /// The whole level, of which `level` is up to 15, and the absolute value of the coefficient.
    #[inline(always)]
    fn value(
        &self,
        sd: &mut SymbolDecoder<'_>,
        level: u16,
        step: u32,
        negative: bool,
    ) -> Result<(u32, u32), Error> {
        let level = u32::from(level);
        if level > 14 {
            // A copy, for `sd` to stay in registers.
            let mut copy = sd.clone();
            let level = golomb(&mut copy)?;
            *sd = copy;
            return Ok((level, self.large(level, step, negative)));
        }
        if self.matrix.is_some() {
            return Ok((level, self.large(level, step, negative)));
        }
        // Below the limit: without a matrix, steps are at most 1828, 7312 and 29247 in 8, 10 and
        // 12 bits.
        Ok((level, (level * step) >> self.shift))
    }

    /// The absolute value of a coefficient whose level has at most 20 bits.
    #[inline(always)]
    fn large(&self, level: u32, step: u32, negative: bool) -> u32 {
        // The low 24 bits of the product are those of the wrapped one.
        let value = (level.wrapping_mul(step) & 0xFF_FFFF) >> self.shift;
        value.min(self.limit - u32::from(!negative))
    }
}

/// Reads the signs of the coefficients of a transform block but the DC, and dequantizes them.
struct Signs {
    dq: Dequantizer,
    bwl: u32,
    bhl: u32,
    /// How much more the coefficients may add up to and have the 16-bit transforms exact: those of
    /// 8-bit pictures always are.
    left: u32,
    /// The sum of the levels.
    sum: u32,
    /// Rows that hold coefficients, at least 1, and the bits that the positions have.
    rows: usize,
    positions: usize,
}

impl Signs {
    /// Reads those of `listed`, items of `nonzero`, from the last. The coefficients go to `coefs`:
    /// column by column in 16 bits, at their position in 32 bits. When `limited` and they add up
    /// to more than `left`, stops and returns how many are not read, then the position and the
    /// value of the one that did not fit.
    #[inline(never)]
    fn read<C: Coef>(
        &mut self,
        out: &mut SymbolDecoder<'_>,
        listed: &[u16],
        coefs: &mut [C; 1024],
        limited: bool,
    ) -> Result<Option<(usize, usize, i32)>, Error> {
        // Local values, which stay in registers.
        let mut sd = out.clone();
        let (bwl, bhl, ac_q) = (self.bwl & 31, self.bhl & 31, self.dq.ac_q);
        let col_mask = (1 << bwl) - 1;
        let (mut left, mut sum, mut last_row, mut positions) =
            (self.left, self.sum, self.rows - 1, self.positions);
        let mut rest = listed.len();
        let mut too_large = None;
        while let Some(&at) = listed[..rest].last() {
            let pos = usize::from(at & POSITION);
            let sign = sd.bit();
            let step = self.dq.step(ac_q, pos);
            let (level, value) = self.dq.value(&mut sd, at >> 10, step, sign)?;
            sum += level;
            let row = pos >> bwl;
            last_row = last_row.max(row);
            positions |= pos;
            // Signs are random: a branch here would be mispredicted half of the time.
            let mask = -i32::from(sign);
            let coef = (value as i32 ^ mask) - mask;
            let to = if C::NARROW {
                (pos & col_mask) << bhl | row
            } else {
                pos
            };
            rest -= 1;
            if limited {
                match left.checked_sub(value) {
                    Some(l) => left = l,
                    None => {
                        too_large = Some((rest, pos, coef));
                        break;
                    }
                }
            }
            coefs[to & 1023] = C::from_i32(coef);
        }
        *out = sd;
        (self.left, self.sum, self.rows, self.positions) = (left, sum, last_row + 1, positions);
        Ok(too_large)
    }
}

/// A coefficient, in 16 bits or not.
trait Coef: Copy {
    const NARROW: bool;
    fn from_i32(v: i32) -> Self;
}

impl Coef for i16 {
    const NARROW: bool = true;
    /// It fits, as `Dequantizer::large` or `narrow_sum()` says.
    #[inline(always)]
    fn from_i32(v: i32) -> Self {
        v as i16
    }
}

impl Coef for i32 {
    const NARROW: bool = false;
    #[inline(always)]
    fn from_i32(v: i32) -> Self {
        v
    }
}

/// `read_golomb()`, for a level above 14.
#[inline(never)]
fn golomb(sd: &mut SymbolDecoder<'_>) -> Result<u32, Error> {
    let mut length = 0;
    loop {
        length += 1;
        if sd.bit() {
            break;
        }
        if length == 32 {
            return Err(Error::Invalid("coefficient golomb length"));
        }
    }
    let mut x = 1u64;
    for _ in 0..length - 1 {
        x = (x << 1) | u64::from(sd.bit());
    }
    Ok(((x + 14) & 0xFFFFF) as u32)
}

/// The position in an item of `nonzero`, below its level up to 15.
const POSITION: u16 = 1023;

/// The level in an item of `levels`, whose 2 top bits are that level up to 3.
const LEVEL_MASK: u32 = 63;

/// Reads the levels of a transform block, up to 15 (§5.11.39).
struct LevelReader<'a, 'h> {
    sd: SymbolDecoder<'h>,
    base: &'a mut [Cdf4; 42],
    br: &'a mut [Cdf4; 21],
    levels: &'a mut [u8; LEVELS],
    /// For 2D transforms.
    places: &'static [Place],
    bwl: u32,
}

/// The item of `levels` for a position, from the context of `coeff_base`, the sum of the nearest
/// levels, and what adds to the context of `coeff_br`.
#[inline(always)]
fn read_level(
    sd: &mut SymbolDecoder<'_>,
    base: &mut [Cdf4; 42],
    br: &mut [Cdf4; 21],
    (base_ctx, mag, br_ctx): (usize, u32, usize),
) -> u8 {
    let level = sd.symbol4(&mut base[base_ctx.min(41)]);
    let mut item = level * 0x41;
    if level > 2 {
        let mag = (((mag & LEVEL_MASK) + 1) >> 1).min(6) as usize;
        let cdf = &mut br[(mag + br_ctx).min(20)];
        for _ in 0..4 {
            let br = sd.symbol4(cdf);
            item += br;
            if br < 3 {
                break;
            }
        }
    }
    item as u8
}

/// The level at the last position of the scan that is not 0.
#[inline(always)]
fn last_level(sd: &mut SymbolDecoder<'_>, eob_cdf: &mut [u16; 4], br_cdf: &mut Cdf4) -> usize {
    let mut level = sd.symbol(eob_cdf) + 1;
    if level > 2 {
        for _ in 0..4 {
            let br = sd.symbol4(br_cdf);
            level += br;
            if br < 3 {
                break;
            }
        }
    }
    level
}

impl<'h> LevelReader<'_, 'h> {
    /// Returns how many positions are not 0; `nonzero` lists them, from the last of the scan,
    /// with their levels.
    fn read<const CLASS: usize>(
        self,
        scan: &[u16],
        eob_cdf: &mut [u16; 4],
        nonzero: &mut [u16; 1024],
    ) -> (usize, SymbolDecoder<'h>) {
        let Some((&eob_pos, rest)) = scan.split_last() else {
            return (0, self.sd);
        };
        let mut sd = self.sd;
        let col_mask = (1usize << self.bwl) - 1;
        let mut count;

        // First position in reverse scan is guaranteed to be the non-zero EOB coefficient.
        {
            let p = usize::from(eob_pos);
            let row = (p >> self.bwl) & 31;
            let col = p & col_mask & 31;
            let start = row * LEVEL_STRIDE + col;
            let first = match CLASS {
                TX_CLASS_2D => row < 2 && col < 2,
                TX_CLASS_HORIZ => col == 0,
                _ => row == 0,
            };
            let ctx = match (p, first) {
                (0, _) => 0,
                (_, true) => 7,
                _ => 14,
            };
            let level = last_level(&mut sd, eob_cdf, &mut self.br[ctx]);
            self.levels[start] = (level | level.min(3) << 6) as u8;
            nonzero[0] = eob_pos | (level as u16) << 10;
            count = 1;
        }

        // The sum of the top bits: when that of the low ones carries, it is over 8.
        let near = |sum: u32| ((sum + 64) >> 7).min(4) as usize;
        let levels = &mut *self.levels;
        if CLASS == TX_CLASS_2D {
            // The DC, whose contexts are its own, comes last.
            let Some((_, places)) = self.places[..rest.len()].split_first() else {
                return (count, sd);
            };
            for &place in places.iter().rev() {
                let around = &mut levels[(place & 2047) as usize..][..2 * LEVEL_STRIDE + 1];
                let level = |at: usize| u32::from(around[at]);
                let mag = level(1) + level(LEVEL_STRIDE) + level(LEVEL_STRIDE + 1);
                let ctx = near(mag + level(2) + level(2 * LEVEL_STRIDE));
                let base = (place >> 21 & 31) as usize;
                let br = (place >> 26) as usize;
                let item = read_level(&mut sd, self.base, self.br, (ctx + base, mag, br));
                // Without a branch on the level: a 0 over a 0, and a position that the next one
                // replaces.
                around[0] = item;
                nonzero[count & 1023] = (place >> 11) as u16 & POSITION | u16::from(item) << 10;
                count += usize::from(item != 0);
            }
            let level = |at: usize| u32::from(levels[at]);
            let mag = level(1) + level(LEVEL_STRIDE) + level(LEVEL_STRIDE + 1);
            let item = read_level(&mut sd, self.base, self.br, (0, mag, 0));
            levels[0] = item;
            nonzero[count & 1023] = u16::from(item) << 10;
            count += usize::from(item != 0);
            return (count, sd);
        }
        for &pos in rest.iter().rev() {
            let p = usize::from(pos);
            let row = (p >> self.bwl) & 31;
            let col = p & col_mask & 31;
            let start = row * LEVEL_STRIDE + col;
            let level = |at: usize| u32::from(levels[start + at]);
            let mag = level(1) + level(LEVEL_STRIDE);
            let (mag, far_sum, along) = if CLASS == TX_CLASS_HORIZ {
                (mag + level(2), level(3) + level(4), col)
            } else {
                (
                    mag + level(2 * LEVEL_STRIDE),
                    level(3 * LEVEL_STRIDE) + level(4 * LEVEL_STRIDE),
                    row,
                )
            };
            let base = usize::from(COEFF_BASE_POS_CTX_OFFSET[along.min(2)]);
            let br = match (p, along) {
                (0, _) => 0,
                (_, 0) => 7,
                _ => 14,
            };
            let ctx = near(mag + far_sum) + base;
            let item = read_level(&mut sd, self.base, self.br, (ctx, mag, br));
            levels[start] = item;
            nonzero[count & 1023] = pos | u16::from(item) << 10;
            count += usize::from(item != 0);
        }
        (count, sd)
    }
}

/// `BlockDecoded` of one plane at the start of a superblock of `w`×`h` units of that plane, of
/// which `sb_w4` columns and `sb_h4` rows are inside the tile: column -1 is decoded inside the
/// tile, and row -1 up to its end.
fn clear_block_decoded(
    flags: &mut [u64; 34],
    (w, h): (usize, usize),
    (sb_w4, sb_h4): (usize, usize),
) {
    flags[0] = (1 << ((w + 1).min(sb_w4) + 1)) - 1;
    for (y, row) in flags[1..h + 2].iter_mut().enumerate() {
        *row = u64::from(y < sb_h4.min(h));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_match_the_positions_of_the_scan() {
        for tx in 0..19 {
            let bwl = TX_WIDTH_LOG2[usize::from(ADJUSTED_TX_SIZE[tx])];
            let (scan, places) = (scan(tx, DCT_DCT), scan_places(tx));
            assert_eq!(scan.len(), places.len());
            for (&pos, &place) in scan.iter().zip(places) {
                let (row, col) = (usize::from(pos >> bwl), usize::from(pos & ((1 << bwl) - 1)));
                assert_eq!((place & 2047) as usize, row * LEVEL_STRIDE + col);
                assert_eq!((place >> 11 & 1023) as u16, pos);
                let base = COEFF_BASE_CTX_OFFSET[tx][row.min(4)][col.min(4)];
                assert_eq!(place >> 21 & 31, u32::from(base));
                assert_eq!(place >> 26, if row < 2 && col < 2 { 7 } else { 14 });
            }
        }
    }

    #[test]
    fn motion_field_entries_go_through_words() {
        for mv in [[0, 0], [4095, -4095], [-4095, 4095], [-1, 7]] {
            for ref_offset in [1, 31] {
                let entry = field_mv(mv, ref_offset);
                assert_ne!(entry, 0);
                assert_eq!(unpack_field_mv(entry), (mv, ref_offset));
            }
        }
    }

    /// Damaged streams have motion vectors that no frame keeps: `i16::MIN` has no absolute value.
    #[test]
    fn motion_vectors_out_of_range_are_not_kept() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/streams/inter.obu");
        let data = std::fs::read(path).unwrap();
        let mut kept = 0;
        for frame in crate::frames(&data, &[]).unwrap() {
            let (seq, fh) = (&frame.sequence, &frame.header);
            let (rows, cols) = (0..fh.mi_rows as usize, 0..fh.mi_cols as usize);
            let cdfs = Cdfs::new(0).into();
            let mut f = FrameState::<u8>::with_area(
                seq,
                fh,
                cdfs,
                rows,
                cols,
                false,
                false,
                &mut Spare::default(),
            );
            for r in 1..8 {
                for (mv, is_kept) in [(-4095, true), (-4096, false), (i16::MIN, false)] {
                    f.units.fill(Unit {
                        refs: [r, NONE],
                        mvs: [[mv, 0]; 2],
                        ..Unit::default()
                    });
                    let saved = f.mvs_to_save(0).is_some_and(|mvs| !mvs.is_empty());
                    assert!(is_kept || !saved, "{mv}");
                    kept += usize::from(saved);
                }
            }
        }
        assert!(kept > 0);
    }

    #[test]
    fn block_decoded_bits_match_the_spec_loop() {
        for (w, h) in [
            (8, 8),
            (16, 16),
            (32, 32),
            (8, 16),
            (16, 8),
            (16, 32),
            (32, 16),
        ] {
            for sb_w4 in 0..40 {
                for sb_h4 in 0..40 {
                    // The loop this replaces: one flag per unit, rows and columns -1 to `w` and `h`.
                    let mut spec = [[false; 34]; 34];
                    for y in -1..=h as isize {
                        for x in -1..=w as isize {
                            spec[(y + 1) as usize][(x + 1) as usize] =
                                (y < 0 && x < sb_w4) || (x < 0 && y < sb_h4 && y < h as isize);
                        }
                    }
                    let mut bits = [u64::MAX; 34];
                    clear_block_decoded(&mut bits, (w, h), (sb_w4 as usize, sb_h4 as usize));
                    for (y, row) in spec.iter().enumerate().take(h + 2) {
                        for (x, &flag) in row.iter().enumerate().take(w + 2) {
                            assert_eq!(
                                bits[y] >> x & 1 != 0,
                                flag,
                                "{w}x{h} {sb_w4} {sb_h4} {x} {y}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// `COLOR_CONTEXTS` against the loops of `get_palette_color_context()`.
    #[test]
    fn color_contexts_match_the_specification() {
        for (i, &found) in COLOR_CONTEXTS.iter().enumerate() {
            let around = [i & 7, i >> 3 & 7, i >> 6];
            let mut scores = [0; 8];
            for (color, weight) in around.into_iter().zip([2, 2, 1]) {
                scores[color] += weight;
            }
            let mut order: Vec<usize> = (0..8).collect();
            order.sort_by_key(|&color| std::cmp::Reverse(scores[color]));
            let hash = scores[order[0]] + 2 * scores[order[1]] + 2 * scores[order[2]];
            let context = match hash {
                8 => 1,
                7 => 2,
                6 => 3,
                5 => 4,
                _ => unreachable!(),
            };
            let expected = order
                .iter()
                .rev()
                .fold(context, |all, color| all << 3 | color);
            assert_eq!(found as usize, expected, "{around:?}");
        }
    }

    #[test]
    fn neg_deinterleave_inverts_the_encoder_mapping() {
        // libaom's av1_neg_interleave, the encoder side.
        fn neg_interleave(x: i32, r: i32, max: i32) -> i32 {
            if r == 0 {
                return x;
            }
            if r >= max - 1 {
                return -x + max - 1;
            }
            let diff = x - r;
            if 2 * r < max {
                if diff.abs() <= r {
                    return if diff > 0 {
                        (diff << 1) - 1
                    } else {
                        (-diff) << 1
                    };
                }
                return x;
            }
            if diff.abs() < max - r {
                return if diff > 0 {
                    (diff << 1) - 1
                } else {
                    (-diff) << 1
                };
            }
            (max - x) - 1
        }
        for max in 1..=8 {
            for r in 0..max {
                for x in 0..max {
                    let coded = neg_interleave(x, r, max);
                    assert_eq!(
                        neg_deinterleave(coded, r, max),
                        x,
                        "x={x} ref={r} max={max}"
                    );
                }
            }
        }
    }

    #[test]
    fn inverse_recenter_covers_the_range() {
        for r in 0..10 {
            let mut seen: Vec<i32> = (0..20).map(|v| inverse_recenter(r, v)).collect();
            seen.sort_unstable();
            assert_eq!(seen, (0..20).collect::<Vec<_>>(), "r={r}");
        }
    }
}
